package com.mux.reactnativeplayer;

import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Set;

/**
 * Joins two independent lifetimes: the renderer's consumer and the Mux session.
 * Only offer/revoke run on arbitrary threads. Main-thread reconciliations read
 * current offers, never a Surface captured by an earlier queued runnable.
 */
final class MuxSurfaceRouter<T> {
    interface Output<T> {
        boolean valid(T target);
        void attach(String session, T target);
        void detach(String session, T target);
    }

    private final Output<T> output;
    private final Map<String, LinkedHashMap<String, T>> offers = new HashMap<>();
    private final Map<String, T> attached = new HashMap<>();
    private final Set<String> open = new HashSet<>();

    MuxSurfaceRouter(Output<T> output) {
        this.output = output;
    }

    synchronized void offer(String session, String consumer, T target) {
        LinkedHashMap<String, T> candidates = offers.get(session);
        if (candidates == null) {
            candidates = new LinkedHashMap<>();
            offers.put(session, candidates);
        }
        // Viro may report readiness twice. A repeated offer from the old
        // consumer must not take the decoder back from its replacement.
        if (candidates.get(consumer) == target) return;
        candidates.remove(consumer);
        candidates.put(consumer, target);
    }

    synchronized void revoke(String session, String consumer) {
        LinkedHashMap<String, T> candidates = offers.get(session);
        if (candidates == null) return;
        candidates.remove(consumer);
        if (candidates.isEmpty()) offers.remove(session);
    }

    private synchronized T current(String session) {
        LinkedHashMap<String, T> candidates = offers.get(session);
        T newest = null;
        if (candidates != null) {
            for (T surface : candidates.values()) {
                if (output.valid(surface)) newest = surface;
            }
        }
        return newest;
    }

    void open(String session) {
        open.add(session);
        reconcile(session);
    }

    void close(String session) {
        open.remove(session);
        reconcile(session);
    }

    void reconcile(String session) {
        T next = open.contains(session) ? current(session) : null;
        T previous = attached.get(session);
        if (previous == next) return;
        // Keep Media3 calls outside the renderer-facing lock. A transition
        // never releases a borrowed Surface or creates another decoder.
        // Set a replacement directly. Clearing the decoder output in between
        // can strand a paused or seeking decoder on a blank surface.
        if (next != null && output.valid(next)) {
            output.attach(session, next);
            attached.put(session, next);
        } else if (previous != null) {
            attached.remove(session);
            output.detach(session, previous);
        }
    }
}
