package com.mux.reactnativeplayer;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import org.junit.Test;

public final class MuxSurfaceRouterTest {
    private final List<String> events = new ArrayList<>();
    private final MuxSurfaceRouter<String> router =
        new MuxSurfaceRouter<>(new MuxSurfaceRouter.Output<String>() {
            @Override public boolean valid(String surface) {
                return !"destroyed".equals(surface);
            }
            @Override public void attach(String id, String surface) {
                events.add(id + "+" + surface);
            }
            @Override public void detach(String id, String surface) {
                events.add(id + "-" + surface);
            }
        });

    @Test public void rendererMayStartFirstAndOutlivePlayer() {
        router.offer("session", "view", "flat");
        router.reconcile("session");
        assertTrue(events.isEmpty());
        router.open("session");
        router.close("session");
        router.close("session");
        router.open("session");
        router.revoke("session", "view");
        router.reconcile("session");
        router.close("session");
        assertEquals(Arrays.asList("session+flat", "session-flat", "session+flat", "session-flat"), events);
    }

    @Test public void lateReadyAndRevokeCannotDisplaceNewConsumer() {
        router.open("s");
        router.offer("s", "old", "a");
        router.reconcile("s");
        router.offer("s", "new", "b");
        router.reconcile("s");
        router.offer("s", "old", "a");
        router.reconcile("s");
        router.revoke("s", "old");
        router.reconcile("s");
        assertEquals(Arrays.asList("s+a", "s+b"), events);
        router.close("s");
        assertEquals(Arrays.asList("s+a", "s+b", "s-b"), events);
    }

    @Test public void sizeChangeAndTemporaryOverrideRestorePriorOffer() {
        router.open("s");
        router.offer("s", "view", "720");
        router.reconcile("s");
        router.offer("s", "view", "1080");
        router.reconcile("s");
        router.offer("s", "other", "override");
        router.reconcile("s");
        router.revoke("s", "other");
        router.reconcile("s");
        assertEquals(Arrays.asList("s+720", "s+1080", "s+override", "s+1080"), events);
    }

    @Test public void pendingTasksDoNotResurrectRevokedOrDestroyedSurfaces() throws Exception {
        router.open("s");
        Thread renderer = new Thread(() -> {
            router.offer("s", "view", "old");
            router.revoke("s", "view");
            router.offer("s", "view", "destroyed");
        });
        renderer.start();
        renderer.join();
        router.reconcile("s");
        router.reconcile("s");
        assertTrue(events.isEmpty());
    }

    @Test public void simultaneousPlayersDoNotShareOutput() {
        router.open("a");
        router.open("b");
        router.offer("a", "same", "first");
        router.offer("b", "same", "second");
        router.reconcile("a");
        router.reconcile("b");
        router.revoke("a", "same");
        router.reconcile("a");
        router.reconcile("b");
        assertEquals(Arrays.asList("a+first", "b+second", "a-first"), events);
    }
}
