package com.mux.reactnativeplayer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SpatialOutputTest {
  private var playing = false
  private var output: String? = null
  private var connections = 0
  private val session = SpatialOutput<String>(true, {
    output = it
    connections++
  }, { playing = it })

  @Test fun playWaitsForRendererAndResumesAfterRecreation() {
    session.request(true)
    assertFalse(playing)
    session.attach("first")
    assertTrue(playing)
    session.detach("first")
    assertFalse(playing)
    session.attach("second")
    assertTrue(playing)
  }

  @Test fun delayedRevocationDoesNotDisconnectNewTarget() {
    session.attach("first")
    session.request(true)
    session.attach("second")
    session.detach("first")
    session.attach("second")
    assertEquals(2, connections)
    assertEquals("second", output)
    assertTrue(playing)
  }

  @Test fun swappingAnAttachedSurfaceDoesNotRestartOrPauseTheDecoder() {
    val targets = mutableListOf<String?>()
    val playEvents = mutableListOf<Boolean>()
    val player = SpatialOutput<String>(true, { targets.add(it) }, { playEvents.add(it) })
    player.attach("window")
    player.request(true)
    player.attach("second")
    player.request(false)
    player.attach("sphere")
    player.detach("second")
    assertEquals(listOf("window", "second", "sphere"), targets)
    assertEquals(listOf(false, true, false), playEvents)
    player.detach("sphere")
    assertEquals(null, targets.last())
  }

  @Test fun suspendPreservesIntentUntilUserPauses() {
    session.request(true)
    session.foreground(false)
    session.attach("first")
    assertFalse(playing)
    session.foreground(true)
    assertTrue(playing)
    session.foreground(false)
    session.request(false)
    session.foreground(true)
    assertFalse(playing)
  }

  @Test fun releaseIsTerminalAndIdempotent() {
    session.attach("first")
    session.request(true)
    session.release()
    session.release()
    session.attach("second")
    assertEquals(2, connections)
    assertEquals(null, output)
    assertFalse(playing)
  }
}
