//! The access token of a connector, renewed shortly before it runs out and once after the
//! server refused it. Several chatkeep processes can renew at once (the gateway at its
//! address and a command such as refresh) and many servers hand out a new refresh token with
//! every renewal, so a renewal holds a lock across processes and reads the Keychain again
//! once it has it: another process may have renewed meanwhile.

use std::time::Duration;

use super::http::HttpError;
use super::lock::FileLock;
use super::mcp::{Failure, mark};
use super::secrets::{Secret, Tokens};
use super::store::{self, State};
use super::{Ctx, http, oauth};

/// How long before it runs out a token is renewed.
const MARGIN: i64 = 60;
const LOCK_WAIT: Duration = Duration::from_secs(30);
const TIMEOUT: Duration = Duration::from_secs(30);

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn fresh(tokens: &Tokens) -> bool {
    tokens.expires_at.is_none_or(|at| at - MARGIN > now())
}

fn read(ctx: &Ctx, key: &str) -> Result<Tokens, Failure> {
    match ctx.keychain.read(key) {
        Ok(Some(Secret::Oauth(tokens))) => Ok(tokens),
        Ok(_) => {
            mark(ctx, key, State::SignInAgain, None);
            Err(Failure::SignIn)
        }
        Err(_) => Err(Failure::Keychain),
    }
}

/// The access token to send. `rejected` is the one the server just refused, if it did.
pub fn access_token(ctx: &Ctx, key: &str, rejected: Option<&str>) -> Result<String, Failure> {
    let usable = |tokens: &Tokens| match rejected {
        Some(rejected) => tokens.access_token != rejected && fresh(tokens),
        None => fresh(tokens),
    };
    let tokens = read(ctx, key)?;
    if usable(&tokens) {
        return Ok(tokens.access_token);
    }
    let _lock = FileLock::acquire(&store::renew_lock(&ctx.home, key), LOCK_WAIT)
        .map_err(|_| Failure::Busy)?;
    let tokens = read(ctx, key)?;
    if usable(&tokens) {
        return Ok(tokens.access_token);
    }
    let Some(refresh) = tokens.refresh_token.clone() else {
        mark(ctx, key, State::SignInAgain, None);
        return Err(Failure::SignIn);
    };
    match oauth::refresh(&http::agent(TIMEOUT), &tokens, &refresh) {
        Ok(answer) => {
            let kept = oauth::keep(answer, Some(refresh), tokens);
            ctx.keychain
                .write(key, &Secret::Oauth(kept.clone()))
                .map_err(|_| Failure::Keychain)?;
            Ok(kept.access_token)
        }
        Err(HttpError::Unreachable) => Err(Failure::Unreachable),
        // Only a refusal of the refresh token itself ends the sign-in. A busy or broken
        // sign-in service is tried again on the next call.
        Err(HttpError::Status {
            code: 400 | 401 | 403,
            ..
        }) => {
            mark(ctx, key, State::SignInAgain, None);
            Err(Failure::SignIn)
        }
        Err(HttpError::Status { code, .. }) => Err(Failure::Status(code)),
        Err(HttpError::Unreadable) => Err(Failure::Unreadable),
    }
}
