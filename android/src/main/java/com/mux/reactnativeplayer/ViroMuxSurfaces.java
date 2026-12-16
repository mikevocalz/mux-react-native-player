package com.mux.reactnativeplayer;

import android.os.Handler;
import android.os.Looper;
import android.view.Surface;
import androidx.annotation.Keep;

/**
 * VRTExternalVideo's per-consumer reflection contract. Use the session ID as
 * sourceKey. Mount a single producer per player and share its material across
 * geometry. During overlapping mounts Media3 follows the newest valid offer.
 */
@Keep
public final class ViroMuxSurfaces {
    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static final MuxSurfaceRouter<Surface> ROUTER =
            new MuxSurfaceRouter<>(new MuxSurfaceRouter.Output<Surface>() {
                @Override public boolean valid(Surface target) {
                    return target.isValid();
                }

                @Override public void attach(String id, Surface target) {
                    MuxSpatialSurfaces.attach(id, target);
                }

                @Override public void detach(String id, Surface target) {
                    MuxSpatialSurfaces.detach(id, target);
                }
            });

    private ViroMuxSurfaces() {}

    public static void provideSurface(String sourceKey, String consumerId, Surface surface,
                                      int width, int height) {
        if (sourceKey == null || consumerId == null || surface == null ||
                width <= 0 || height <= 0 || !surface.isValid()) {
            throw new IllegalArgumentException("Invalid Viro surface offer");
        }
        ROUTER.offer(sourceKey, consumerId, surface);
        reconcile(sourceKey);
    }

    public static void revokeSurface(String sourceKey, String consumerId) {
        ROUTER.revoke(sourceKey, consumerId);
        reconcile(sourceKey);
    }

    private static void reconcile(String id) {
        if (Looper.myLooper() == Looper.getMainLooper()) {
            ROUTER.reconcile(id);
        } else {
            MAIN.post(() -> ROUTER.reconcile(id));
        }
    }

    static void open(String id) {
        requireMainThread();
        ROUTER.open(id);
    }

    static void close(String id) {
        requireMainThread();
        ROUTER.close(id);
    }

    private static void requireMainThread() {
        if (Looper.myLooper() != Looper.getMainLooper()) {
            throw new IllegalStateException("Mux session must change outputs on the main thread");
        }
    }
}
