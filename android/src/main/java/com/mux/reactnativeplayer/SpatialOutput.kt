package com.mux.reactnativeplayer

/**
 * Main-thread state machine. Playback intent survives transient surface loss and
 * suspension. A stale detach must never disconnect a replacement renderer.
 */
internal class SpatialOutput<T : Any>(
  foreground: Boolean,
  private val setOutput: (T?) -> Unit,
  private val setPlaying: (Boolean) -> Unit,
) {
  private var target: T? = null
  private var visible = foreground
  private var requested = false
  private var released = false
  val attached: Boolean get() = target != null

  fun attach(next: T) {
    if (released || target === next) return
    val hadTarget = attached
    setOutput(next)
    target = next
    // A replacement changes only where frames go, never play/pause intent.
    if (!hadTarget) reconcile()
  }

  fun detach(previous: T) {
    if (previous !== target) return
    target = null
    reconcile()
    setOutput(null)
  }

  fun foreground(value: Boolean) {
    visible = value
    reconcile()
  }

  fun request(value: Boolean) {
    requested = value
    reconcile()
  }

  fun release() {
    if (released) return
    released = true
    target?.let(::detach)
  }

  private fun reconcile() {
    setPlaying(!released && visible && attached && requested)
  }
}
