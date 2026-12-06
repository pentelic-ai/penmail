import Darwin
import Foundation
#if canImport(FoundationModels)
import FoundationModels
#endif

// Strictly on-device bridge to Apple's FoundationModels framework.
// Never makes network calls and never routes mail to cloud compute models.

private let pmStatusOk: Int32 = 0
private let pmStatusUnavailable: Int32 = 1
private let pmStatusGenerationError: Int32 = 2
private let pmStatusTimeout: Int32 = 3
private let pmStatusInvalidInput: Int32 = 4

private let pmAvailAvailable: Int32 = 0
private let pmAvailUnsupportedDevice: Int32 = 1
private let pmAvailAppleIntelligenceDisabled: Int32 = 2
private let pmAvailModelNotReady: Int32 = 3
private let pmAvailUnavailable: Int32 = 4

private let pmTimeoutSeconds: Int = 30

#if canImport(FoundationModels) && arch(arm64)
@available(macOS 26.0, *)
@Generable
private struct PmThreadSummaryOutput {
    @Guide(description: "Three concise, factual bullet points summarizing the thread, with no leading dashes or bullet characters.")
    var bullets: [String]

    @Guide(description: "Three brief, natural quick-reply suggestions under 40 characters each.")
    var quickReplies: [String]
}

@available(macOS 26.0, *)
@Generable
private struct PmMorningBriefingOutput {
    @Guide(description: "One concise paragraph of two to three plain sentences summarizing today's important threads.")
    var summary: String
}

private struct ThreadSummaryPayload: Encodable {
    let bullets: [String]
    let quick_replies: [String]
}

private struct MorningBriefingPayload: Encodable {
    let summary: String
}

private final class SyncBox<T>: @unchecked Sendable {
    private let lock = NSLock()
    private var value: Result<T, Error>?

    func store(_ result: Result<T, Error>) {
        lock.lock()
        value = result
        lock.unlock()
    }

    func load() -> Result<T, Error>? {
        lock.lock()
        defer { lock.unlock() }
        return value
    }
}

@available(macOS 26.0, *)
private func runBlocking<T: Sendable>(
    _ work: @escaping @Sendable () async throws -> T
) -> Result<T, Error>? {
    let sem = DispatchSemaphore(value: 0)
    let box = SyncBox<T>()
    Task.detached(priority: .userInitiated) {
        defer { sem.signal() }
        do {
            let value = try await work()
            box.store(.success(value))
        } catch {
            box.store(.failure(error))
        }
    }
    let waited = sem.wait(timeout: .now() + .seconds(pmTimeoutSeconds))
    if waited == .timedOut {
        return nil
    }
    return box.load()
}

@available(macOS 26.0, *)
private func onDeviceModel() -> SystemLanguageModel {
    SystemLanguageModel(
        useCase: .general,
        guardrails: .permissiveContentTransformations
    )
}
#endif

private func dupCString(_ text: String) -> UnsafeMutablePointer<CChar>? {
    text.withCString { strdup($0) }
}

@_cdecl("pm_ai_fm_free_string")
public func pm_ai_fm_free_string(_ ptr: UnsafeMutablePointer<CChar>?) {
    if let ptr {
        free(ptr)
    }
}

@_cdecl("pm_ai_fm_availability")
public func pm_ai_fm_availability() -> Int32 {
    #if canImport(FoundationModels) && arch(arm64)
    if #available(macOS 26.0, *) {
        switch SystemLanguageModel.default.availability {
        case .available:
            return pmAvailAvailable
        case .unavailable(.deviceNotEligible):
            return pmAvailUnsupportedDevice
        case .unavailable(.appleIntelligenceNotEnabled):
            return pmAvailAppleIntelligenceDisabled
        case .unavailable(.modelNotReady):
            return pmAvailModelNotReady
        @unknown default:
            return pmAvailUnavailable
        }
    }
    return pmAvailUnsupportedDevice
    #else
    return pmAvailUnsupportedDevice
    #endif
}

@_cdecl("pm_ai_fm_summarize_thread")
public func pm_ai_fm_summarize_thread(
    _ promptPtr: UnsafePointer<CChar>?,
    _ outJson: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>?,
    _ outErr: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>?
) -> Int32 {
    outJson?.pointee = nil
    outErr?.pointee = nil

    guard let promptPtr else {
        outErr?.pointee = dupCString("null prompt pointer")
        return pmStatusInvalidInput
    }
    let prompt = String(cString: promptPtr)

    #if canImport(FoundationModels) && arch(arm64)
    if #available(macOS 26.0, *) {
        guard SystemLanguageModel.default.isAvailable else {
            return pmStatusUnavailable
        }
        let instructions = """
        You summarize email threads strictly from the provided text on the user's Mac.
        Be factual, concise, and calm. Never invent dates, amounts, or commitments.
        Return exactly 3 short summary bullets and 3 brief quick-reply options written from the recipient's point of view replying to the latest sender.
        """
        guard let result = runBlocking({ () async throws -> String in
            let session = LanguageModelSession(
                model: onDeviceModel(),
                instructions: instructions
            )
            let options = GenerationOptions(temperature: 0.2, maximumResponseTokens: 256)
            let response = try await session.respond(
                to: prompt,
                generating: PmThreadSummaryOutput.self,
                options: options
            )
            let payload = ThreadSummaryPayload(
                bullets: response.content.bullets,
                quick_replies: response.content.quickReplies
            )
            let data = try JSONEncoder().encode(payload)
            return String(decoding: data, as: UTF8.self)
        }) else {
            outErr?.pointee = dupCString("on-device summary timed out")
            return pmStatusTimeout
        }
        switch result {
        case .success(let json):
            outJson?.pointee = dupCString(json)
            return pmStatusOk
        case .failure(let error):
            outErr?.pointee = dupCString(String(describing: error))
            return pmStatusGenerationError
        }
    }
    return pmStatusUnavailable
    #else
    return pmStatusUnavailable
    #endif
}

@_cdecl("pm_ai_fm_morning_briefing")
public func pm_ai_fm_morning_briefing(
    _ promptPtr: UnsafePointer<CChar>?,
    _ outJson: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>?,
    _ outErr: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>?
) -> Int32 {
    outJson?.pointee = nil
    outErr?.pointee = nil

    guard let promptPtr else {
        outErr?.pointee = dupCString("null prompt pointer")
        return pmStatusInvalidInput
    }
    let prompt = String(cString: promptPtr)

    #if canImport(FoundationModels) && arch(arm64)
    if #available(macOS 26.0, *) {
        guard SystemLanguageModel.default.isAvailable else {
            return pmStatusUnavailable
        }
        let instructions = """
        You write a brief morning email briefing strictly from the provided inbox items on the user's Mac.
        Write one concise, factual paragraph (2 to 3 sentences) highlighting what needs attention first.
        Never invent details not present in the input. No markdown headings or bullet lists.
        """
        guard let result = runBlocking({ () async throws -> String in
            let session = LanguageModelSession(
                model: onDeviceModel(),
                instructions: instructions
            )
            let options = GenerationOptions(temperature: 0.2, maximumResponseTokens: 180)
            let response = try await session.respond(
                to: prompt,
                generating: PmMorningBriefingOutput.self,
                options: options
            )
            let payload = MorningBriefingPayload(summary: response.content.summary)
            let data = try JSONEncoder().encode(payload)
            return String(decoding: data, as: UTF8.self)
        }) else {
            outErr?.pointee = dupCString("on-device briefing timed out")
            return pmStatusTimeout
        }
        switch result {
        case .success(let json):
            outJson?.pointee = dupCString(json)
            return pmStatusOk
        case .failure(let error):
            outErr?.pointee = dupCString(String(describing: error))
            return pmStatusGenerationError
        }
    }
    return pmStatusUnavailable
    #else
    return pmStatusUnavailable
    #endif
}
