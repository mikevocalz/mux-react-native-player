#if os(iOS)
import AVFoundation
import Foundation
import MuxPlayerSwift
import UIKit

enum MuxSpatialError: LocalizedError {
  case unavailable, invalidSource, invalidCommand, protectedContent, duplicateSession

  var errorDescription: String? {
    switch self {
    case .unavailable: return "Spatial playback session unavailable."
    case .invalidSource: return "Invalid spatial video source."
    case .invalidCommand: return "Invalid spatial player command or value."
    case .protectedContent: return "Protected video cannot use an external texture."
    case .duplicateSession: return "A spatial session already owns this source key."
    }
  }
}

/// Expo invokes both entry points on main. A scene can change geometry without
/// touching the session, its Data monitor, playback position or selected track.
final class MuxSpatialSessions {
  private var sessions: [String: MuxSpatialSession] = [:]

  func open(_ id: String, source: MuxVideoSourceRecord,
            emit: @escaping ([String: Any]) -> Void) throws {
    guard !id.isEmpty, !source.playbackId.isEmpty else { throw MuxSpatialError.invalidSource }
    guard sessions[id] == nil else { throw MuxSpatialError.duplicateSession }
    guard source.drmToken == nil else { throw MuxSpatialError.protectedContent }
    // Validate domain, clipping and resolution before handing the ID to Mux.
    _ = try MuxPlaybackURL.make(
      playbackId: source.playbackId, playbackToken: source.playbackToken,
      customDomain: source.customDomain, minResolution: source.minResolution,
      maxResolution: source.maxResolution, renditionOrder: source.renditionOrder,
      assetStartTime: source.clipping?.assetStartTime, assetEndTime: source.clipping?.assetEndTime
    )
    let session = try MuxSpatialSession(id, source: source, emit: emit)
    sessions[id] = session
    session.start()
  }

  func command(_ id: String, _ command: String, _ value: Double) throws {
    if command == "release" {
      sessions.removeValue(forKey: id)?.release()
      return
    }
    guard let session = sessions[id] else { throw MuxSpatialError.unavailable }
    try session.command(command, value)
  }

  func releaseAll() {
    sessions.values.forEach { $0.release() }
    sessions.removeAll()
  }
}

private final class MuxSpatialSession: NSObject, AVPlayerItemLegibleOutputPushDelegate {
  private let id: String
  private let layer: AVPlayerLayer
  private let player: AVPlayer
  private let item: AVPlayerItem
  private let captions = AVPlayerItemLegibleOutput(mediaSubtypesForNativeRepresentation: [])
  private var emit: (([String: Any]) -> Void)?
  private var timer: Timer?
  private var observers: [NSObjectProtocol] = []
  private var captionGroup: AVMediaSelectionGroup?
  private var caption = ""
  private var firstFrame = false
  private var looping = false
  private var wantsPlay = false
  private var attached = false
  private var inactive = false
  private var ended = false
  private var failed = false
  private var rate: Float = 1

  init(_ id: String, source: MuxVideoSourceRecord,
       emit: @escaping ([String: Any]) -> Void) throws {
    let layer = AVPlayerLayer()
    // Offscreen AVPlayerLayer anchors Mux Data's lifetime only. Viro receives
    // decoded buffers from the item, never a snapshot of an iOS view.
    layer.prepare(
      playbackID: source.playbackId,
      playbackOptions: source.toPlaybackOptions(),
      monitoringOptions: source.toMonitoringOptions(playerName: "MuxSpatial-\(UUID().uuidString)")
    )
    guard let player = layer.player, let item = player.currentItem else {
      layer.stopMonitoring()
      throw MuxSpatialError.unavailable
    }
    self.id = id
    self.layer = layer
    self.player = player
    self.item = item
    self.emit = emit
    super.init()
  }

  func start() {
    // Headless playback can be the first media in an app. Respect a host that
    // already configured audio, especially a simultaneous microphone session.
    let audio = AVAudioSession.sharedInstance()
    if audio.category == .soloAmbient {
      do {
        try audio.setCategory(.playback, mode: .moviePlayback, policy: .longFormVideo)
      } catch {
        try? audio.setCategory(.playback, mode: .moviePlayback)
      }
    }
    player.pause()
    player.allowsExternalPlayback = false
    MuxSpatialVideoFrames.attach(item, sourceKey: id) { [weak self] visible in
      guard let self, self.emit != nil else { return }
      self.attached = visible
      if visible {
        self.resumeIfNeeded()
      } else {
        self.firstFrame = false
        self.player.pause()
      }
      self.publish()
    }
    captions.suppressesPlayerRendering = true
    captions.setDelegate(self, queue: .main)
    item.add(captions)
    let asset = item.asset
    asset.loadValuesAsynchronously(forKeys: ["availableMediaCharacteristicsWithMediaSelectionOptions"]) { [weak self] in
      DispatchQueue.main.async {
        guard let self, self.emit != nil else { return }
        self.captionGroup = asset.mediaSelectionGroup(forMediaCharacteristic: .legible)
        self.publish()
      }
    }

    let center = NotificationCenter.default
    observers = [
      center.addObserver(forName: .AVPlayerItemDidPlayToEndTime, object: item, queue: .main) { [weak self] _ in
        guard let self, self.emit != nil else { return }
        self.caption = ""
        if self.looping && self.wantsPlay {
          self.player.seek(to: .zero)
          self.resumeIfNeeded()
        } else {
          self.ended = true
          self.wantsPlay = false
        }
        self.publish()
      },
      center.addObserver(forName: .AVPlayerItemFailedToPlayToEndTime, object: item, queue: .main) { [weak self] _ in
        self?.failed = true
        self?.publish()
      },
      center.addObserver(forName: UIApplication.willResignActiveNotification, object: nil, queue: .main) { [weak self] _ in
        self?.inactive = true
        self?.player.pause()
        self?.publish()
      },
      center.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main) { [weak self] _ in
        self?.inactive = false
        self?.resumeIfNeeded()
        self?.publish()
      }
    ]
    timer = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { [weak self] _ in self?.publish() }
    publish()
  }

  func command(_ command: String, _ value: Double) throws {
    guard value.isFinite else { throw MuxSpatialError.invalidCommand }
    switch command {
    case "play":
      if ended { player.seek(to: .zero) }
      ended = false
      wantsPlay = true
      resumeIfNeeded()
    case "pause":
      wantsPlay = false
      player.pause()
    case "seekTo":
      let seconds = item.duration.seconds
      let target = max(0, seconds.isFinite ? min(seconds, value) : value)
      guard target < Double(Int64.max / 600) else { throw MuxSpatialError.invalidCommand }
      ended = false
      caption = ""
      player.seek(to: CMTime(seconds: target, preferredTimescale: 600))
    case "setMuted": player.isMuted = value != 0
    case "setVolume": player.volume = Float(max(0, min(1, value)))
    case "setLoop": looping = value != 0
    case "setPlaybackRate":
      guard (0.25...4.0).contains(value) else { throw MuxSpatialError.invalidCommand }
      rate = Float(value)
      resumeIfNeeded()
    case "setCaptionTrack":
      guard let index = Int(exactly: value) else { throw MuxSpatialError.invalidCommand }
      if let group = captionGroup {
        guard index == -1 || group.options.indices.contains(index) else { throw MuxSpatialError.invalidCommand }
        item.select(index < 0 ? nil : group.options[index], in: group)
        caption = ""
      } else if index != -1 {
        throw MuxSpatialError.invalidCommand
      }
    default: throw MuxSpatialError.invalidCommand
    }
    publish()
  }

  private func resumeIfNeeded() {
    if wantsPlay && attached && !inactive && !failed { player.rate = rate }
  }

  func legibleOutput(_ output: AVPlayerItemLegibleOutput, didOutputAttributedStrings strings: [NSAttributedString],
                     nativeSampleBuffers: [Any], forItemTime itemTime: CMTime) {
    guard output === captions, emit != nil else { return }
    caption = strings.map(\.string).joined(separator: "\n")
    publish()
  }

  private func publish() {
    guard let emit else { return }
    let status: String
    if failed || item.status == .failed || player.status == .failed {
      status = "error"
      failed = true
    } else if ended {
      status = "ended"
    } else if item.status != .readyToPlay {
      status = "loading"
    } else if player.timeControlStatus == .playing {
      status = "playing"
    } else if wantsPlay && attached && !inactive {
      status = "buffering"
    } else {
      status = "paused"
    }
    let position = item.currentTime().seconds
    let duration = item.duration.seconds
    firstFrame = attached && (firstFrame || MuxSpatialVideoFrames.hasFrame(sourceKey: id))
    let buffered = item.loadedTimeRanges.map { $0.timeRangeValue }
      .filter { $0.start.seconds <= position && position <= $0.start.seconds + $0.duration.seconds }
      .map { $0.start.seconds + $0.duration.seconds }
      .filter { $0.isFinite }
      .max()
    let tracks = captionGroup?.options ?? []
    let selected = captionGroup.flatMap { item.currentMediaSelection.selectedMediaOption(in: $0) }
    let index = selected.flatMap { tracks.firstIndex(of: $0) } ?? -1
    var state: [String: Any] = [
      "id": id, "status": status, "playing": status == "playing",
      "currentTime": position.isFinite ? max(0, position) : 0,
      "duration": duration.isFinite ? max(0, duration) : 0,
      "bufferedPosition": buffered ?? (position.isFinite ? max(0, position) : 0),
      "surfaceAttached": attached, "isLive": item.duration.isIndefinite,
      "muted": player.isMuted, "volume": player.volume,
      "loop": looping, "playbackRate": rate, "firstFrame": firstFrame,
      "captionTracks": tracks.map(\.displayName), "captionTrack": index,
      "caption": index < 0 ? "" : caption
    ]
    // Never send signed playback URLs or request details in public events.
    if failed { state["error"] = "Spatial playback failed." }
    emit(state)
  }

  func release() {
    emit = nil
    timer?.invalidate()
    timer = nil
    observers.forEach { NotificationCenter.default.removeObserver($0) }
    observers.removeAll()
    player.pause()
    captions.setDelegate(nil, queue: nil)
    item.remove(captions)
    MuxSpatialVideoFrames.detach(item, sourceKey: id)
    layer.stopMonitoring()
    player.replaceCurrentItem(with: nil)
    layer.player = nil
  }
}
#endif
