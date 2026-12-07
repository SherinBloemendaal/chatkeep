import Foundation
import Observation

/// One change to the gateway, run for real once the user confirms it in its dialog.
///
/// Unlike `WriteFlow` it shows no preview first: each gateway dialog asks exactly one thing
/// (add this address, sign out of this connector), and a dry run would either ask the server
/// the same question again or show nothing the dialog does not already say. Try Again runs the
/// same command again.
@MainActor
@Observable
public final class GatewayRun<Payload: ReportPayload> {
    public enum Stage {
        case idle
        case running
        case done(Response<Payload>)
        case failed(ChatkeepError)
    }

    public private(set) var stage = Stage.idle
    private var task: Task<Void, Never>?

    public init() {}

    public var isRunning: Bool {
        if case .running = stage { return true }
        return false
    }

    public var error: ChatkeepError? {
        if case .failed(let error) = stage { return error }
        return nil
    }

    /// Why it was refused, from the tool's reason word.
    public var refusal: GatewayRefusal? { error.map(GatewayRefusal.init) }

    /// Runs `command` with `-y`. `input` goes on stdin and is not kept. `done` runs once it ended,
    /// also after a failure, but not after `stop()`.
    @discardableResult
    public func run(
        _ command: WriteCommand<Payload>,
        input: Data? = nil,
        with runner: ChatkeepRunner,
        then done: @escaping @MainActor (Response<Payload>?) -> Void = { _ in }
    ) -> Task<Void, Never> {
        task?.cancel()
        stage = .running
        let task = Task {
            do throws(ChatkeepError) {
                let response = try await runner.run(command.command(.apply), input: input)
                guard !Task.isCancelled else { return }
                stage = .done(response)
                done(response)
            } catch {
                guard !Task.isCancelled, error.kind != .cancelled else { return }
                stage = .failed(error)
                done(nil)
            }
        }
        self.task = task
        return task
    }

    /// Stops a run whose command may be stopped (a sign-in): the tool is ended and leaves
    /// everything as it was. Any other run goes on to its end; only its answer is dropped.
    public func stop() {
        task?.cancel()
        task = nil
        stage = .idle
    }

    /// Back to the start, after a failure the user has seen.
    public func reset() {
        guard !isRunning else { return }
        stage = .idle
    }
}
