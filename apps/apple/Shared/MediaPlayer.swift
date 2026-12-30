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

    func configure(width: UInt32, height: UInt32, fps: UInt32, codec: UInt32) -> Bool {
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
            if samples != nil { flush(removeImage: false) }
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

    func video(_ bytes: UnsafePointer<UInt8>?, count: Int, time: Int64) -> Int32 {
        queue.sync {
            guard active, let samples else { return -1 }
            guard flushing == 0 else { return 1 }
            guard renderer.status != .failed, !renderer.requiresFlushToResumeDecoding else { return -1 }
            // Let Rust retain the head of its bounded queue while the decoder is busy.
            guard renderer.isReadyForMoreMediaData else { return 1 }
            guard let sample = samples.make(bytes, count: count, time: time) else { return -1 }
            renderer.enqueue(sample)
            return 0
        }
    }

    typealias AudioResult = RemoteAudioPlayer.WriteResult

    func audio(_ bytes: UnsafePointer<UInt8>?, count: Int) -> AudioResult {
        queue.sync { audioPlayer.write(bytes, count: count) }
    }

    func mute() { queue.sync { audioPlayer.mute() } }

    func stop() {
        queue.async {
            guard self.active else { return }
            self.active = false
            self.audioPlayer.stop()
            if self.samples != nil {
                self.samples = nil
                self.flush(removeImage: true)
            }
        }
    }
}
