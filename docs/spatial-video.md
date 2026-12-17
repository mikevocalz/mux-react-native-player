# Native Mux video in Viro

Install this fork in the native host and rebuild it. The published Mux 0.3 package lacks these exports. Keep the Expo plugin setup in the README. A scene also needs Viro 3.5 with external video enabled and the matching Viro External media, mux and ui packages.

```tsx
import { getMuxSpatialModule } from "@mux/mux-react-native-player";
import { createMuxAdapter } from "@viro-external/mux";
import { MuxSpatialPlayerPanel } from "@viro-external/ui";

const adapter = createMuxAdapter(getMuxSpatialModule());

export function Panorama({ playbackId }: { playbackId: string }) {
  return <MuxSpatialPlayerPanel adapter={adapter} source={playbackId}
    title="Panorama" projection="equirectangular" presentation="360"
    position={[0, -0.44, -1.6]} />;
}
```

Mount the component at the scene root. Use a stitched, monoscopic 2:1 equirectangular asset. A Mux playback ID can also reference a normal windowed video. Leave both projection and presentation unset for that case. Use a playback JWT for signed assets. Keep signing keys and Mux Robots credentials on the server. Protected assets require a separate secure playback view.

## Lifetime

The adapter opens one player per source and provides a unique key to ViroExternalVideo. A material can move from a quad to a curved mesh or inward facing sphere without restarting that player. Replacing the asset, retrying, or changing a quality cap starts a new native session. Seek times use seconds. Disable the timeline when the stream has no seekable duration.

Android Media3 borrows Viro's Surface. The renderer owns its lifetime. On Apple, AVPlayerItemVideoOutput hands pixel buffers to Viro. The Expo bridge carries controls and status, never frame bytes. Wait for firstFrame before removing a poster. An Android surface offer alone does not mean a frame has rendered.

The iOS module uses MuxPlayerSwift. A native visionOS host can compile MuxSpatialVideoFrames.h and .m with its own AVPlayerItem and pair attach(_:sourceKey:onSurfaceChange:) with detach(_:sourceKey:). The Expo module here targets iOS and Android. TV retains the normal MuxVideoView. Web can use Viro's browser video path where HLS is supported.

## Device checks

Use a labeled 360 test reel with a visible horizon and a moving timecode. Verify the forward seam, eye orientation and audio sync. Pause, drag the window, switch between Flat and 360°, seek, then background and resume. Open a second player to check isolation. Close both during buffering and check for stray audio and retained surfaces. Repeat with a signed source, a live stream and a failed authorization. Record the device, OS, renderer, build type and commit for each result.

## Automated playback checks

[Spatial playback on virtual devices](../.github/workflows/spatial-playback.yml) runs the two native tests with a local calibration clip. The clip is a 12-second, 640 × 320 monoscopic panorama encoded as H.264 with AAC audio. The gold dot starts at the front, moves to the right and crosses the back seam at six seconds. Each second has a short tone and a matching visual cue. The tests need no Mux credentials.

- On macOS with Xcode and an iPhone simulator runtime, run `bash test/device/ios/run.sh "$PWD/test/device/panorama.mp4"`. The test creates its own simulator. It checks the production AVPlayer frame producer, the dot's position in decoded frames, paused frame handoff, seeking, stale consumers and output disposal.
- With a running Android API 35 emulator, JDK 17, Kotlin, SDK 36 and build tools 36.0.0, run `bash test/device/android/run.sh "$PWD/test/device/panorama.mp4"`. The test drives the production surface router and playback state machine using a platform decoder and two TextureViews. It checks actual pixels, pause, seek, surface replacement and release.

Both tests use local media to isolate the frame and surface contracts. They do not test network delivery, the full Viro renderer, headset optics or audible sync. Use the device checklist above for those checks.
