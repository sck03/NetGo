import AVFoundation

/// Accessed only on the media queue, including system audio notifications.
/// Route/interruption recovery never changes the session's audio authorization.
final class RemoteAudioPlayer {
    enum WriteResult { case accepted, disabled, failed }
    private let queue: DispatchQueue
    private let session = AVAudioSession.sharedInstance()
    private let format = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 48000,
                                      channels: 2, interleaved: false)!
    private var observers = [NSObjectProtocol]()
    private var active = false
    private var presenting = false
    private var disabled = true
    private var deviceFailed = false
    private var muted = false
    private var interrupted = false
    private var sessionActive = false
    private var engine: AVAudioEngine?
    private var node: AVAudioPlayerNode?
    private var pending = 0
    private var generation: UInt64 = 0
    private var buffers = [AVAudioPCMBuffer]()

    init(queue: DispatchQueue) {
        self.queue = queue
        let center = NotificationCenter.default
        observers.append(center.addObserver(forName: AVAudioSession.interruptionNotification,
                                            object: session, queue: nil) { [weak self] note in
            guard let raw = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt,
                  let type = AVAudioSession.InterruptionType(rawValue: raw) else { return }
            let options = (note.userInfo?[AVAudioSessionInterruptionOptionKey] as? UInt) ?? 0
            self?.queue.async { [weak self] in
                guard let self, active else { return }
                if type == .began {
                    interrupted = true
                    sessionActive = false
                    reset(deactivate: false)
                } else if AVAudioSession.InterruptionOptions(rawValue: options).contains(.shouldResume) {
                    interrupted = false
                }
            }
        })
        observers.append(center.addObserver(forName: AVAudioSession.routeChangeNotification,
                                            object: session, queue: nil) { [weak self] note in
            guard let raw = note.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt,
                  let reason = AVAudioSession.RouteChangeReason(rawValue: raw),
                  [.newDeviceAvailable, .oldDeviceUnavailable, .override, .routeConfigurationChange].contains(reason)
            else { return }
            self?.queue.async { [weak self] in
                guard let self, active, !disabled, !interrupted else { return }
                // Rebuild lazily for the new hardware rate/channel layout.
                // Keep the audio session active so recovery cannot trigger a
                // deactivate/reactivate route-change loop.
                reset(deactivate: false)
            }
        })
        observers.append(center.addObserver(forName: AVAudioSession.mediaServicesWereResetNotification,
                                            object: session, queue: nil) { [weak self] _ in
            self?.queue.async { [weak self] in
                guard let self else { return }
                sessionActive = false
                reset(deactivate: false)
            }
        })
    }

    deinit {
        observers.forEach { NotificationCenter.default.removeObserver($0) }
        if sessionActive { try? session.setActive(false, options: .notifyOthersOnDeactivation) }
    }

    func start() {
        active = true
        disabled = false
        deviceFailed = false
        muted = false
        interrupted = false
    }

    func setPresenting(_ value: Bool) {
        guard presenting != value else { return }
        presenting = value
        if !value { reset() }
    }

    func write(_ bytes: UnsafePointer<UInt8>?, count: Int) -> WriteResult {
        guard active, let bytes, count > 0, count % 4 == 0, count <= 3840 else { return .failed }
        guard presenting, !muted, !disabled, !deviceFailed, !interrupted else { return .accepted }
        if engine == nil {
            let next = AVAudioEngine(), player = AVAudioPlayerNode()
            next.attach(player)
            next.connect(player, to: next.mainMixerNode, format: format)
            do {
                if !sessionActive {
                    try session.setCategory(.playback, mode: .default)
                    try session.setActive(true)
                    sessionActive = true
                }
                try next.start()
                player.play()
                engine = next
                node = player
            } catch {
                next.stop()
                reset()
                deviceFailed = true
                return .disabled
            }
        }
        guard pending < 8, let buffer = buffers.popLast() ?? AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 960),
              let channels = buffer.floatChannelData else { return .accepted }
        buffer.frameLength = AVAudioFrameCount(count / 4)
        let pcm = UnsafeRawBufferPointer(start: bytes, count: count)
        for frame in 0..<Int(buffer.frameLength) {
            for channel in 0..<2 {
                let raw = pcm.loadUnaligned(fromByteOffset: frame * 4 + channel * 2, as: Int16.self)
                channels[channel][frame] = Float(Int16(littleEndian: raw)) / 32768
            }
        }
        pending += 1
        let epoch = generation
        node?.scheduleBuffer(buffer) { [weak self] in
            self?.queue.async { [weak self] in
                guard let self, generation == epoch else { return }
                pending -= 1
                buffers.append(buffer)
            }
        }
        return .accepted
    }

    func setMuted(_ value: Bool) {
        guard active, !disabled else { return }
        if !value { deviceFailed = false }
        guard value != muted else { return }
        muted = value
        if value { reset() }
    }
    func disable() { disabled = true; reset() }
    func stop() { active = false; disabled = true; reset() }

    private func reset(deactivate: Bool = true) {
        generation &+= 1
        node?.stop()
        engine?.stop()
        node = nil
        engine = nil
        pending = 0
        buffers.removeAll(keepingCapacity: true)
        if deactivate {
            if sessionActive { try? session.setActive(false, options: .notifyOthersOnDeactivation) }
            sessionActive = false
        }
    }
}
