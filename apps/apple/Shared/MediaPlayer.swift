import AVFoundation
import VideoToolbox

final class MediaPlayer {
    static let supportsAV1 = VTIsHardwareDecodeSupported(kCMVideoCodecType_AV1)
    let layer: AVSampleBufferDisplayLayer
    private let renderer: AVSampleBufferVideoRenderer
    private let queue: DispatchQueue
    private let audioPlayer: RemoteAudioPlayer
    private var active = false
    private var flushing = 0
    private var samples: VideoSamples?
    private var display: UInt64?
    private var generation: UInt64 = 0
    private var awaitingFrame: (() -> Void)?
    private var stalled = false
    init() {
        let queue = DispatchQueue(label: "org.netgo.media", qos: .userInteractive)
        self.queue = queue
        audioPlayer = RemoteAudioPlayer(queue: queue)
        let layer = AVSampleBufferDisplayLayer()
        layer.videoGravity = .resizeAspect
        self.layer = layer
        renderer = layer.sampleBufferRenderer
    }

    func start() {
        queue.sync {
            active = true
            audioPlayer.start()
        }
    }

    // System file selection preserves video decoder state as a deliberate
    // exception. Real background transitions stop the session in ClientModel.
    // Audio can be discarded independently without needing a new keyframe.
    func setPresenting(_ value: Bool) {
        queue.sync { audioPlayer.setPresenting(value) }
    }

    func configure(width: UInt32, height: UInt32, fps: UInt32, codec: UInt32,
                   display: UInt64?, firstFrame: @escaping () -> Void) -> Bool {
        guard (2...UInt32(ClientContract.maxVideoSide)).contains(width),
              (2...UInt32(ClientContract.maxVideoSide)).contains(height),
              width * height <= UInt32(ClientContract.maxVideoPixels),
              (1...UInt32(ClientContract.maxVideoFps)).contains(fps),
              codec == ClientContract.codecH264 ||
                (codec == ClientContract.codecAv1 && Self.supportsAV1) else { return false }
        return queue.sync {
            guard active else { return false }
            // A same-format callback is also Rust's explicit decoder restart.
            guard let next = VideoSamples(codec: codec, width: width, height: height, fps: fps) else { return false }
            generation &+= 1
            stalled = false
            if samples != nil { flush(removeImage: self.display != display) }
            self.display = display
            awaitingFrame = firstFrame
            samples = next
            return true
        }
    }

    private func flush(removeImage: Bool) {
        flushing += 1
        renderer.flush(removingDisplayedImage: removeImage) { [weak self] in
            self?.didFlush()
        }
    }

    private func didFlush() {
        queue.async { self.flushing -= 1 }
    }

    // Only probe after a new sample has been submitted. A replaced decoder
    // can neither resume input nor fail its successor. No steady-state timer.
    private func checkPresentation(_ epoch: UInt64, attempt: Int, ready: @escaping () -> Void) {
        queue.asyncAfter(deadline: .now() + .milliseconds(32)) { [weak self] in
            guard let self, active, generation == epoch else { return }
            let presented: Bool
            if #available(iOS 17.4, *) {
                presented = layer.isReadyForDisplay
            } else {
                presented = renderer.status == .rendering
            }
            if presented { ready() }
            else if attempt >= 60 { stalled = true }
            else { checkPresentation(epoch, attempt: attempt + 1, ready: ready) }
        }
    }

    func video(_ bytes: UnsafePointer<UInt8>?, count: Int, time: Int64) -> Int32 {
        queue.sync {
            guard active, !stalled, let samples else { return -1 }
            guard flushing == 0 else { return 1 }
            guard renderer.status != .failed, !renderer.requiresFlushToResumeDecoding else { return -1 }
            // Let Rust retain the head of its bounded queue while the decoder is busy.
            guard renderer.isReadyForMoreMediaData else { return 1 }
            guard let sample = samples.make(bytes, count: count, time: time) else { return -1 }
            renderer.enqueue(sample)
            if let ready = awaitingFrame {
                awaitingFrame = nil
                checkPresentation(generation, attempt: 0, ready: ready)
            }
            return 0
        }
    }

    typealias AudioResult = RemoteAudioPlayer.WriteResult

    func audio(_ bytes: UnsafePointer<UInt8>?, count: Int) -> AudioResult {
        queue.sync { audioPlayer.write(bytes, count: count) }
    }

    func disableAudio() { queue.async { self.audioPlayer.disable() } }
    func setMuted(_ muted: Bool) { queue.async { self.audioPlayer.setMuted(muted) } }

    func stop() {
        queue.async {
            guard self.active else { return }
            self.active = false
            self.generation &+= 1
            self.awaitingFrame = nil
            self.display = nil
            self.audioPlayer.stop()
            if self.samples != nil {
                self.samples = nil
                self.flush(removeImage: true)
            }
        }
    }
}
