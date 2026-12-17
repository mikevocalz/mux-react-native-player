package com.mux.reactnativeplayer

import android.app.Activity
import android.media.MediaPlayer
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.Surface
import android.view.TextureView
import android.view.WindowManager
import android.widget.LinearLayout

/**
 * A local Android decoder supplies frames to two platform textures through the
 * production router and playback state machine. No Mux service or headset is required.
 */
class SurfaceSmoke : Activity(), MuxSurfaceRouter.Output<Surface> {
  private val main = Handler(Looper.getMainLooper())
  private val player = MediaPlayer()
  private val router = MuxSurfaceRouter(this)
  private val key = "cinema"
  private var ready = false
  private var sought = false
  private var released = false
  private val output = SpatialOutput<Surface>(true, player::setSurface) { playing ->
    if (ready) {
      if (playing) player.start() else player.pause()
    }
  }

  override fun valid(target: Surface) = target.isValid
  override fun attach(session: String, target: Surface) = output.attach(target)
  override fun detach(session: String, target: Surface) = output.detach(target)

  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
    val first = TextureView(this)
    val second = TextureView(this)
    val views = LinearLayout(this)
    views.orientation = LinearLayout.VERTICAL
    for (view in listOf(first, second)) views.addView(view, LinearLayout.LayoutParams(-1, 0, 1f))
    setContentView(views)
    player.setOnErrorListener { _, what, extra -> error("MediaPlayer error: $what / $extra") }
    player.setOnSeekCompleteListener { sought = true }
    player.setOnPreparedListener {
      check(it.videoWidth == 640 && it.videoHeight == 320) { "Unexpected panorama dimensions" }
      ready = true
      output.request(true)
    }
    assets.openFd("panorama.mp4").use { player.setDataSource(it.fileDescriptor, it.startOffset, it.length) }
    waitUntil({ first.isAvailable && second.isAvailable }) {
      val window = Surface(first.surfaceTexture!!)
      val sphere = Surface(second.surfaceTexture!!)
      router.offer(key, "window", window)
      router.open(key)
      player.prepareAsync()
      checkWindow(first, second, window, sphere)
    }
  }

  private fun checkWindow(first: TextureView, second: TextureView, window: Surface, sphere: Surface) {
    waitUntil({ ready && player.currentPosition >= 250 && hasPicture(first) }) {
      output.request(false)
      val pausedAt = player.currentPosition
      main.postDelayed({
        check(!player.isPlaying && kotlin.math.abs(player.currentPosition - pausedAt) < 150) { "Pause drift" }
        player.seekTo(6000L, MediaPlayer.SEEK_CLOSEST)
        waitUntil({ sought && player.currentPosition in 5500..6500 }) {
          switchToSphere(second, window, sphere)
        }
      }, 400)
    }
  }

  private fun switchToSphere(second: TextureView, window: Surface, sphere: Surface) {
    router.offer(key, "sphere", sphere)
    router.reconcile(key)
    // A late revoke from the original renderer must leave the replacement alive.
    router.revoke(key, "window")
    router.reconcile(key)
    check(output.attached)
    output.request(true)
    waitUntil({ player.currentPosition >= 6300 && hasPicture(second) }) {
      router.revoke(key, "sphere")
      router.reconcile(key)
      check(!output.attached && !player.isPlaying) { "Playback survived the last revoke" }
      router.close(key)
      release()
      check(window.isValid && sphere.isValid) { "The player released a renderer-owned surface" }
      window.release()
      sphere.release()
      Log.i("MuxSurfaceTest", "PASS ${intent.getStringExtra("run")} 640x320 picture, pause, seek, handoff, stale revoke and teardown")
      finish()
    }
  }

  // Inspect rendered pixels. Time progression or a frame callback alone could be audio or black frames.
  private fun hasPicture(view: TextureView): Boolean {
    val bitmap = view.getBitmap(160, 80) ?: return false
    val pixels = IntArray(160 * 80)
    bitmap.getPixels(pixels, 0, 160, 0, 0, 160, 80)
    bitmap.recycle()
    return pixels.count { (it and 0xff) > 100 } >= 8
  }

  private fun waitUntil(condition: () -> Boolean, action: () -> Unit) {
    if (condition()) action() else main.postDelayed({ waitUntil(condition, action) }, 100)
  }

  private fun release() {
    if (released) return
    released = true
    main.removeCallbacksAndMessages(null)
    output.release()
    player.release()
  }

  override fun onDestroy() {
    release()
    super.onDestroy()
  }
}
