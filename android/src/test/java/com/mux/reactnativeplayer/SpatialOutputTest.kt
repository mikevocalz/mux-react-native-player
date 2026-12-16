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
