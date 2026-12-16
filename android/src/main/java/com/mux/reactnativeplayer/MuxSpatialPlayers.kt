package com.mux.reactnativeplayer

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.view.Surface
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.Player
import androidx.media3.common.TrackSelectionOverride
import androidx.media3.common.Tracks
import androidx.media3.common.util.UnstableApi
import com.facebook.react.bridge.ReactContext
import com.facebook.react.common.LifecycleState
import com.mux.player.MuxPlayer

/** One set per Expo runtime. All playback and surface operations run on the main looper. */
internal class MuxSpatialPlayers(private val emit: (Map<String, Any>) -> Unit) {
  private val main = Handler(Looper.getMainLooper())
  private val sessions = mutableMapOf<String, SpatialSession>()
  @Volatile private var destroyed = false

  fun open(context: Context, id: String, source: MuxVideoSourceRecord) {
    check(!destroyed)
    require(id.isNotBlank() && source.playbackId.isNotBlank()) { "Missing spatial ID or playback ID" }
    require(source.drmToken.isNullOrBlank()) { "Spatial textures cannot accept protected playback" }
    release(id)
    check(id !in MuxSpatialSurfaces.active) { "Another runtime owns this spatial ID" }
    val foreground = (context as? ReactContext)?.lifecycleState == LifecycleState.RESUMED
    val session = SpatialSession(context.applicationContext, id, source, foreground) { event ->
      if (!destroyed) emit(event)
    }
    sessions[id] = session
    MuxSpatialSurfaces.active[id] = session
    try {
      session.prepare(source)
      ViroMuxSurfaces.open(id)
    } catch (error: Throwable) {
      release(id)
      throw error
    }
  }

  fun command(id: String, command: String, value: Double) {
    if (command == "release") return release(id)
    check(!destroyed)
    require(value.isFinite())
    val session = checkNotNull(sessions[id]) { "No active spatial session" }
    session.command(command, value)
  }

  fun foreground(active: Boolean) = onMain {
    if (!destroyed) sessions.values.forEach { it.output.foreground(active) }
  }

  fun destroy() {
    destroyed = true
    onMain { sessions.keys.toList().forEach(::release) }
  }

  private fun release(id: String) {
    val session = sessions.remove(id) ?: return
    try {
      ViroMuxSurfaces.close(id)
    } finally {
      MuxSpatialSurfaces.active.remove(id)
      session.release()
    }
  }

  private fun onMain(action: () -> Unit) {
    if (Looper.myLooper() == Looper.getMainLooper()) action() else main.post { action() }
  }
}

/** Viro owns the Surface. Media3 borrows it until the matching detach. */
internal object MuxSpatialSurfaces {
  val active = mutableMapOf<String, SpatialSession>()

  @JvmStatic fun attach(id: String, surface: Surface) {
    check(Looper.myLooper() == Looper.getMainLooper())
    if (!surface.isValid) return
    active[id]?.attach(surface)
  }

  @JvmStatic fun detach(id: String, surface: Surface) {
    check(Looper.myLooper() == Looper.getMainLooper())
    active[id]?.detach(surface)
  }
}

@OptIn(UnstableApi::class)
internal class SpatialSession(
  context: Context,
  private val id: String,
  source: MuxVideoSourceRecord,
  foreground: Boolean,
  private val emit: (Map<String, Any>) -> Unit,
) : Player.Listener {
  private val handler = Handler(Looper.getMainLooper())
  private val player: MuxPlayer
  val output: SpatialOutput<Surface>
  private var muted = false
  private var volume = 1.0
  private var released = false
  private var firstFrame = false
  private var captions = emptyList<Pair<Tracks.Group, Int>>()

  init {
    MuxPreloadManager.consume(source.playbackId)
    val builder = MuxPlayer.Builder(context)
      .enableSmartCache(true)
      .addMonitoringData(source.toCustomerData())
    source.metadata?.envKey?.takeIf { it.isNotBlank() }?.let { builder.setMuxDataEnv(it) }
    player = builder.build()
    output = SpatialOutput(foreground, { surface ->
      firstFrame = false
      player.setVideoSurface(surface)
    }, { playing -> player.playWhenReady = playing })
  }

  fun prepare(source: MuxVideoSourceRecord) {
    player.addListener(this)
    player.setMediaItem(source.toMediaItem())
    player.prepare()
    publish()
  }

  fun attach(surface: Surface) {
    output.attach(surface)
    publish()
  }

  fun detach(surface: Surface) {
    output.detach(surface)
    publish()
  }

  fun command(name: String, value: Double) {
    when (name) {
      "play" -> {
        if (player.playbackState == Player.STATE_ENDED) player.seekToDefaultPosition()
        output.request(true)
      }
      "pause" -> output.request(false)
      "seekTo" -> {
        val target = (value.coerceAtLeast(0.0) * 1000).toLong()
        val duration = player.duration
        player.seekTo(if (duration > 0) target.coerceAtMost(duration) else target)
      }
      "setMuted" -> {
        muted = value != 0.0
        player.volume = if (muted) 0f else volume.toFloat()
      }
      "setVolume" -> {
        volume = value.coerceIn(0.0, 1.0)
        if (!muted) player.volume = volume.toFloat()
      }
      "setLoop" -> player.repeatMode = if (value != 0.0) Player.REPEAT_MODE_ONE else Player.REPEAT_MODE_OFF
      "setPlaybackRate" -> player.setPlaybackSpeed(value.coerceIn(0.25, 4.0).toFloat())
      "setCaptionTrack" -> {
        val index = value.toInt()
        require(value == index.toDouble() && index >= -1 && index < captions.size)
        val selection = player.trackSelectionParameters.buildUpon()
          .clearOverridesOfType(C.TRACK_TYPE_TEXT)
          .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, index == -1)
        if (index >= 0) {
          val (group, track) = captions[index]
          selection.setOverrideForType(TrackSelectionOverride(group.mediaTrackGroup, listOf(track)))
        }
        player.trackSelectionParameters = selection.build()
      }
      else -> throw IllegalArgumentException("Unknown spatial playback command")
    }
    publish()
  }

  override fun onRenderedFirstFrame() {
    firstFrame = output.attached
  }

  override fun onTracksChanged(tracks: Tracks) {
    captions = tracks.groups.filter { it.type == C.TRACK_TYPE_TEXT }.flatMap { group ->
      (0 until group.length).filter { group.isTrackSupported(it) }.map { group to it }
    }
  }

  override fun onEvents(player: Player, events: Player.Events) {
    if (!released) publish()
  }

  private val tick = Runnable { publish() }

  private fun publish() {
    if (released) return
    handler.removeCallbacks(tick)
    val failure = player.playerError
    val status = when {
      failure != null -> "error"
      player.playbackState == Player.STATE_ENDED -> "ended"
      player.playbackState == Player.STATE_BUFFERING -> "buffering"
      player.isPlaying -> "playing"
      player.playbackState == Player.STATE_READY -> "paused"
      else -> "loading"
    }
    val selected = captions.indexOfFirst { (group, track) -> group.isTrackSelected(track) }
    val event = mutableMapOf<String, Any>(
      "id" to id,
      "status" to status,
      "currentTime" to player.currentPosition.coerceAtLeast(0L) / 1000.0,
      "duration" to player.duration.coerceAtLeast(0L) / 1000.0,
      "bufferedPosition" to player.bufferedPosition.coerceAtLeast(0L) / 1000.0,
      "isLive" to player.isCurrentMediaItemLive,
      "playing" to player.isPlaying,
      "muted" to muted,
      "volume" to volume,
      "playbackRate" to player.playbackParameters.speed.toDouble(),
      "loop" to (player.repeatMode == Player.REPEAT_MODE_ONE),
      "surfaceAttached" to output.attached,
      "firstFrame" to firstFrame,
      "caption" to if (selected < 0) "" else player.currentCues.cues.mapNotNull { it.text?.toString() }.joinToString("\n"),
      "captionTrack" to selected,
      "captionTracks" to captions.mapIndexed { index, (group, track) ->
        val format = group.getTrackFormat(track)
        format.label ?: format.language ?: "Captions ${index + 1}"
      },
    )
    // Signed URLs may occur in underlying exception messages.
    if (failure != null) event["error"] = failure.errorCodeName
    emit(event)
    if (player.isPlaying || status == "buffering") handler.postDelayed(tick, 250)
  }

  fun release() {
    released = true
    handler.removeCallbacks(tick)
    player.removeListener(this)
    try {
      output.release()
    } finally {
      player.release()
    }
  }
}
