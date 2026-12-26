import Foundation
import NaturalLanguage
import Translation

public typealias Answer = @convention(c) (UnsafeMutableRawPointer, Int32, UnsafePointer<CChar>) -> Bool

private struct Job: Decodable {
  let from: String?
  let to: String?
  let page: String?
  let sample: String
  let texts: [String]
}

private struct Listener: @unchecked Sendable {
  let context: UnsafeMutableRawPointer
  let answer: Answer

  func callAsFunction(_ index: Int32, _ text: String) -> Bool {
    text.withCString { answer(context, index, $0) }
  }
}

private enum Refusal: Error {
  case unknownLanguage
  case sameLanguage(String)
  case notInstalled(String, String)
  case unsupported(String, String)
}

private let started: Int32 = -1
private let ended: Int32 = -2

private func detected(_ job: Job) -> String? {
  let recognizer = NLLanguageRecognizer()
  recognizer.processString(job.sample)
  let best = recognizer.languageHypotheses(withMaximum: 1).first
  if let best, best.value > 0.6 || job.page == nil {
    return best.key.rawValue
  }
  return job.page
}

private func name(_ language: Locale.Language) -> String {
  language.minimalIdentifier
}

private func same(_ one: Locale.Language, _ other: Locale.Language) -> Bool {
  one.languageCode == other.languageCode && one.script == other.script
}

private func run(_ job: Job, _ listener: Listener) async throws {
  guard let from = job.from ?? detected(job) else { throw Refusal.unknownLanguage }
  let source = Locale.Language(identifier: from)
  let target = Locale.Language(identifier: job.to ?? Locale.preferredLanguages.first ?? "en")
  if same(source, target) { throw Refusal.sameLanguage(name(target)) }
  switch await LanguageAvailability().status(from: source, to: target) {
  case .installed: break
  case .supported: throw Refusal.notInstalled(name(source), name(target))
  default: throw Refusal.unsupported(name(source), name(target))
  }
  guard listener(started, "\(name(source)) \(name(target))") else { return }
  let session = TranslationSession(installedSource: source, target: target)
  let requests = job.texts.enumerated().map { TranslationSession.Request(sourceText: $1, clientIdentifier: String($0)) }
  for try await response in session.translate(batch: requests) {
    guard let index = response.clientIdentifier.flatMap(Int32.init) else { continue }
    guard listener(index, response.targetText) else { return }
  }
}

@_cdecl("orbweave_translate")
public func orbweaveTranslate(_ request: UnsafePointer<CChar>, _ context: UnsafeMutableRawPointer, _ answer: Answer) {
  let listener = Listener(context: context, answer: answer)
  let bytes = Data(String(cString: request).utf8)
  Task.detached(priority: .userInitiated) {
    var result = ""
    do {
      try await run(JSONDecoder().decode(Job.self, from: bytes), listener)
    } catch Refusal.unknownLanguage {
      result = "unknown_language"
    } catch Refusal.sameLanguage(let language) {
      result = "same_language \(language)"
    } catch Refusal.notInstalled(let from, let to) {
      result = "not_installed \(from) \(to)"
    } catch Refusal.unsupported(let from, let to) {
      result = "unsupported \(from) \(to)"
    } catch {
      result = "failed \(error.localizedDescription)"
    }
    _ = listener(ended, result)
  }
}
