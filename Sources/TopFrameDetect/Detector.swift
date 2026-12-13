import Foundation

struct ScanResult: Decodable {
    var kind: String
    var verdict: String
    var score: Double?
    var evidence: [String]
    var milliseconds: Int
    var passages: [Double]?
    var cached: Bool?
    var profile: String?

    var title: String {
        switch verdict {
        case "declared_ai": return "AI declared"
        case "likely_ai": return "Likely AI-generated"
        case "low_signal": return "Low AI signal"
        case "mixed": return "Mixed signals"
        default: return "Uncertain"
        }
    }
}

struct ScanRequest: Encodable {
    let kind: String
    let data: String
    var options: [String: String]? = nil
}

private struct WorkerFailure: Decodable, LocalizedError {
    let error: String
    var errorDescription: String? { error }
}

final class DetectorWorker {
    init() { signal(SIGPIPE, SIG_IGN) }

    private let queue = DispatchQueue(label: "detect.inference", qos: .utility)
    private var process: Process?
    private var input: FileHandle?
    private var output: FileHandle?

    private func start() throws {
        let worker = try Self.executable()
        let process = Process()
        let requests = Pipe()
        let responses = Pipe()
        process.executableURL = worker
        process.arguments = ["--desktop"]
        process.standardInput = requests
        process.standardOutput = responses
        process.standardError = FileHandle.nullDevice
        try process.run()
        self.process = process
        input = requests.fileHandleForWriting
        output = responses.fileHandleForReading
    }

    static func executable() throws -> URL {
        guard let worker = Bundle.main.resourceURL?.appendingPathComponent("worker/detector"),
              FileManager.default.isExecutableFile(atPath: worker.path) else {
            throw WorkerFailure(error: "Worker missing. Open the packaged Top Frame Detect.app.")
        }
        return worker
    }

    private func reset() {
        try? input?.close()
        try? output?.close()
        if process?.isRunning == true { process?.terminate() }
        process = nil
        input = nil
        output = nil
    }

    private func read(_ handle: FileHandle, count: Int) throws -> Data {
        var response = Data()
        while response.count < count {
            guard let data = try handle.read(upToCount: count - response.count), !data.isEmpty else {
                throw WorkerFailure(error: "Detector closed before replying.")
            }
            response.append(data)
        }
        return response
    }

    private func run(_ request: ScanRequest) throws -> ScanResult {
        let json = try JSONEncoder().encode(request)
        guard json.count <= 17 * 1024 * 1024 else {
            throw WorkerFailure(error: "This input exceeds the scan size limit.")
        }
        for attempt in 0...1 {
            do {
                if process?.isRunning != true {
                    reset()
                    try start()
                }
                guard let input, let output, let child = process else { throw WorkerFailure(error: "Detector unavailable.") }
                let timeout = DispatchWorkItem { if child.isRunning { child.terminate() } }
                DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + 25, execute: timeout)
                defer { timeout.cancel() }
                var length = UInt32(json.count).littleEndian
                let header = withUnsafeBytes(of: &length) { Data($0) }
                try input.write(contentsOf: header)
                try input.write(contentsOf: json)
                let responseHeader = try read(output, count: 4)
                let count = Int(responseHeader.withUnsafeBytes { UInt32(littleEndian: $0.loadUnaligned(as: UInt32.self)) })
                guard (1...32_768).contains(count) else { throw WorkerFailure(error: "Invalid detector response.") }
                let body = try read(output, count: count)
                if let failure = try? JSONDecoder().decode(WorkerFailure.self, from: body) {
                    throw failure
                }
                return try JSONDecoder().decode(ScanResult.self, from: body)
            } catch let failure as WorkerFailure where process?.isRunning == true {
                throw failure
            } catch {
                reset()
                if attempt == 1 { throw error }
            }
        }
        throw WorkerFailure(error: "Detector unavailable.")
    }

    func scan(_ request: ScanRequest, completion: @escaping (Result<ScanResult, Error>) -> Void) {
        queue.async {
            let result = Result { try self.run(request) }
            DispatchQueue.main.async { completion(result) }
        }
    }
}
