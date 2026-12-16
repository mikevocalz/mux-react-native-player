import { requireOptionalNativeModule } from 'expo-modules-core';
import { Platform } from 'react-native';
import { normalizeMuxVideoSource } from './normalizeSource';
import type { MuxVideoSource, NormalizedMuxVideoSource, MuxPlaybackStatus } from './types';

export type MuxSpatialEvent = {
  id: string;
  status: MuxPlaybackStatus;
  currentTime: number;
  duration: number;
  muted: boolean;
  volume: number;
  loop: boolean;
  playbackRate: number;
  playing: boolean;
  firstFrame: boolean;
  captionTracks: string[];
  captionTrack: number;
  caption: string;
  isLive?: boolean;
  bufferedPosition?: number;
  surfaceAttached?: boolean;
  error?: string;
};

type SpatialModule = {
  openSpatialPlayer(id: string, source: NormalizedMuxVideoSource): Promise<void>;
  spatialCommand(id: string, command: string, value: number): Promise<void>;
  addListener(name: 'onSpatialUpdate', listener: (event: MuxSpatialEvent) => void): { remove(): void };
};

/** Optional headless output for a native texture host. Mobile and TV views remain independent. */
export function getMuxSpatialModule() {
  if (Platform.isTV || (Platform.OS !== 'ios' && Platform.OS !== 'android')) return null;
  const native = requireOptionalNativeModule<SpatialModule>('MuxReactNativePlayer');
  if (!native?.openSpatialPlayer || !native.spatialCommand) return null;
  return {
    async open(id: string, source: MuxVideoSource) {
      const normalized = normalizeMuxVideoSource(source);
      if (normalized.drmToken) throw new Error('Protected playback requires a secure player view.');
      await native.openSpatialPlayer(id, { ...normalized, sourceId: id });
    },
    command(id: string, command: string, value: number) {
      return native.spatialCommand(id, command, value);
    },
    subscribe(listener: (event: MuxSpatialEvent) => void) {
      const subscription = native.addListener('onSpatialUpdate', listener);
      return () => subscription.remove();
    },
  };
}
