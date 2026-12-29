import AVFoundation
import VideoToolbox

final class MediaPlayer {
    static let supportsAV1 = VTIsHardwareDecodeSupported(kCMVideoCodecType_AV1)
    let layer: AVSampleBufferDisplayLayer
    private let renderer: AVSampleBufferVideoRenderer
    private let queue = DispatchQueue(label: "org.netgo.media", qos: .userInteractive)
    private var active = false
    private var presenting = true
    private var flushing = 0
    private var samples: VideoSamples?
    private var audioEngine: AVAudioEngine?
    private var audioNode: AVAudioPlayerNode?
    private var pendingAudio = 0
    private var audioDisabled = true
    private var audioGeneration: UInt64 = 0
    private let audioFormat = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 48000,
                                            channels: 2, interleaved: false)!

    init() {
        let layer = AVSampleBufferDisplayLayer()
        layer.videoGravity = .resizeAspect
        self.layer = layer
        renderer = layer.sampleBufferRenderer
    }

    func start() {
        queue.sync {
            active = true
            audioDisabled = false
        }
    }

    // System file selection preserves video decoder state as a deliberate
    // exception. Real background transitions stop the session in ClientModel.
    // Audio can be discarded independently without needing a new keyframe.
    func setPresenting(_ value: Bool) {
        queue.sync {
            guard presenting != value else { return }
            presenting = value
            if !value {
                let disabled = audioDisabled
                resetAudio()
                audioDisabled = disabled
            }
        }
    }

    func configure(width: UInt32, height: UInt32, codec: UInt32) -> Bool {
        guard codec == ClientContract.codecH264 ||
                (codec == ClientContract.codecAv1 && Self.supportsAV1) else { return false }
        return queue.sync {
            guard active else { return false }
            if samples?.width == width, samples?.height == height, samples?.codec == codec { return true }
            guard let next = VideoSamples(codec: codec, width: width, height: height) else { return false }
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

    enum AudioResult { case accepted, disabled, failed }

    func audio(_ bytes: UnsafePointer<UInt8>?, count: Int) -> AudioResult {
        queue.sync {
            guard active, let bytes, count > 0, count % 4 == 0, count <= 3840 else { return .failed }
            if !presenting || audioDisabled { return .accepted }
            if audioEngine == nil {
                let engine = AVAudioEngine()
                let node = AVAudioPlayerNode()
                engine.attach(node)
                engine.connect(node, to: engine.mainMixerNode, format: audioFormat)
                do {
                    try engine.start()
                    node.play()
                    audioEngine = engine
                    audioNode = node
                } catch {
                    engine.stop()
                    audioDisabled = true
                    return .disabled
                }
            }
            guard pendingAudio < 8,
                  let buffer = AVAudioPCMBuffer(pcmFormat: audioFormat, frameCapacity: AVAudioFrameCount(count / 4)),
                  let channels = buffer.floatChannelData else { return .accepted }
            buffer.frameLength = buffer.frameCapacity
            let pcm = UnsafeRawBufferPointer(start: bytes, count: count)
            for frame in 0..<Int(buffer.frameLength) {
                for channel in 0..<2 {
                    let raw = pcm.loadUnaligned(fromByteOffset: frame * 4 + channel * 2, as: Int16.self)
                    channels[channel][frame] = Float(Int16(littleEndian: raw)) / 32768
                }
            }
            pendingAudio += 1
            let epoch = audioGeneration
            audioNode?.scheduleBuffer(buffer) { [weak self] in self?.playedAudio(epoch) }
            return .accepted
        }
    }

    private func playedAudio(_ epoch: UInt64) {
        queue.async {
            if self.audioGeneration == epoch { self.pendingAudio -= 1 }
        }
    }

    private func resetAudio() {
        audioGeneration &+= 1
        audioDisabled = true
        audioNode?.stop()
        audioEngine?.stop()
        audioNode = nil
        audioEngine = nil
        pendingAudio = 0
    }

    func mute() { queue.sync { resetAudio() } }

    func stop() {
        queue.async {
            guard self.active else { return }
            self.active = false
            self.resetAudio()
            if self.samples != nil {
                self.samples = nil
                self.flush(removeImage: true)
            }
        }
    }
}
