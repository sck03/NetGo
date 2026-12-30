import AVFoundation
import NetGoApple
import VideoToolbox

private final class DecoderProbe {
    private let lock = NSLock()
    private var decoded = false
    func complete(status: OSStatus, image: CVImageBuffer?) {
        lock.lock()
        decoded = status == noErr && image != nil
        lock.unlock()
    }
    var succeeded: Bool {
        lock.lock()
        defer { lock.unlock() }
        return decoded
    }
}

/// Lives on the media queue. Rust owns reusable framing storage, Core Media
/// receives one independent compressed copy before the network callback returns.
final class VideoSamples {
    let width: UInt32
    let height: UInt32
    let codec: UInt32
    private let fps: UInt32
    private let converter: OpaquePointer
    private var description: CMVideoFormatDescription?
    private var config = Data()
    private var pps = Data()
    private var needsProbe = false

    init?(codec: UInt32, width: UInt32, height: UInt32, fps: UInt32) {
        guard let converter = ng_apple_video_create(codec, width, height) else { return nil }
        self.converter = converter
        self.width = width
        self.height = height
        self.codec = codec
        self.fps = fps
    }

    deinit { ng_apple_video_destroy(converter) }

    private func updateFormat(_ sample: ng_apple_sample) -> Bool {
        guard sample.config.size > 0 else { return description != nil }
        guard let pointer = sample.config.data else { return false }
        let next = Data(bytes: pointer, count: sample.config.size)
        let second = sample.pps.size > 0 ? Data(bytes: sample.pps.data!, count: sample.pps.size) : Data()
        if description != nil, config == next, pps == second { return true }

        var format: CMVideoFormatDescription?
        let result: OSStatus
        if codec == ClientContract.codecAv1 {
            let atoms = ["av1C": next]
            let extensions = [kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms as String: atoms]
            result = CMVideoFormatDescriptionCreate(
                allocator: nil, codecType: kCMVideoCodecType_AV1, width: Int32(width), height: Int32(height),
                extensions: extensions as CFDictionary, formatDescriptionOut: &format)
        } else {
            guard let pps = sample.pps.data, !second.isEmpty else { return false }
            let pointers = [pointer, pps]
            let sizes = [next.count, second.count]
            result = CMVideoFormatDescriptionCreateFromH264ParameterSets(
                allocator: nil, parameterSetCount: 2, parameterSetPointers: pointers,
                parameterSetSizes: sizes, nalUnitHeaderLength: 4, formatDescriptionOut: &format)
        }
        guard result == noErr, let format else { return false }
        let size = CMVideoFormatDescriptionGetDimensions(format)
        guard size.width == Int32(width), size.height == Int32(height) else { return false }
        description = format
        config = next
        pps = second
        needsProbe = true
        return true
    }

    private func probe(_ sample: CMSampleBuffer, format: CMVideoFormatDescription) -> Bool {
        // Discovery alone says nothing about this profile, dimensions or stream.
        // Probe the first real access unit, then leave presentation to the renderer.
        let specification = [
            kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder as String: true,
            kVTVideoDecoderSpecification_RequireHardwareAcceleratedVideoDecoder as String:
                codec == ClientContract.codecAv1
        ]
        let result = DecoderProbe()
        var callback = VTDecompressionOutputCallbackRecord(
            decompressionOutputCallback: { context, _, status, _, image, _, _ in
                guard let context else { return }
                Unmanaged<DecoderProbe>.fromOpaque(context).takeUnretainedValue()
                    .complete(status: status, image: image)
            }, decompressionOutputRefCon: Unmanaged.passUnretained(result).toOpaque())
        var decoder: VTDecompressionSession?
        guard VTDecompressionSessionCreate(
            allocator: nil, formatDescription: format, decoderSpecification: specification as CFDictionary,
            imageBufferAttributes: nil, outputCallback: &callback, decompressionSessionOut: &decoder) == noErr,
              let decoder else { return false }
        defer { VTDecompressionSessionInvalidate(decoder) }
        guard VTSessionSetProperty(decoder, key: kVTDecompressionPropertyKey_RealTime,
                                   value: kCFBooleanTrue) == noErr else { return false }
        guard VTDecompressionSessionDecodeFrame(decoder, sampleBuffer: sample, flags: [],
                                                frameRefcon: nil, infoFlagsOut: nil) == noErr,
              VTDecompressionSessionWaitForAsynchronousFrames(decoder) == noErr else { return false }
        return result.succeeded
    }

    func make(_ bytes: UnsafePointer<UInt8>?, count: Int, time: Int64) -> CMSampleBuffer? {
        var packet = ng_apple_sample()
        guard ng_apple_video_convert(converter, bytes, count, &packet) == 0,
              updateFormat(packet), let description, let picture = packet.picture.data else { return nil }
        var length = packet.picture.size
        var block: CMBlockBuffer?
        guard CMBlockBufferCreateWithMemoryBlock(
            allocator: nil, memoryBlock: nil, blockLength: length, blockAllocator: nil,
            customBlockSource: nil, offsetToData: 0, dataLength: length, flags: 0,
            blockBufferOut: &block) == noErr, let block,
            CMBlockBufferReplaceDataBytes(with: picture, blockBuffer: block, offsetIntoDestination: 0,
                                          dataLength: length) == noErr else { return nil }

        var timing = CMSampleTimingInfo(duration: CMTime(value: 1, timescale: CMTimeScale(fps)),
                                        presentationTimeStamp: CMTime(value: time, timescale: 10_000_000),
                                        decodeTimeStamp: .invalid)
        var sample: CMSampleBuffer?
        guard CMSampleBufferCreateReady(
            allocator: nil, dataBuffer: block, formatDescription: description, sampleCount: 1,
            sampleTimingEntryCount: 1, sampleTimingArray: &timing, sampleSizeEntryCount: 1,
            sampleSizeArray: &length, sampleBufferOut: &sample) == noErr, let sample,
            let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: true),
            let entry = CFArrayGetValueAtIndex(attachments, 0) else { return nil }
        // On iOS 17 the typed displayImmediately accessor is unavailable.
        let dictionary = Unmanaged<CFMutableDictionary>.fromOpaque(entry).takeUnretainedValue()
        CFDictionarySetValue(dictionary, Unmanaged.passUnretained(kCMSampleAttachmentKey_DisplayImmediately).toOpaque(),
                             Unmanaged<CFBoolean>.passUnretained(kCFBooleanTrue).toOpaque())
        if needsProbe {
            guard probe(sample, format: description) else { return nil }
            needsProbe = false
        }
        return sample
    }
}
