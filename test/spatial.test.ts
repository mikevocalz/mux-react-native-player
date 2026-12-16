import { afterEach, expect, it, vi } from 'vitest';
import { getMuxSpatialModule } from '../src/spatial';

const host = vi.hoisted(() => ({
  platform: { OS: 'android', isTV: false },
  openSpatialPlayer: vi.fn(),
  spatialCommand: vi.fn(),
  remove: vi.fn(),
  addListener: vi.fn(),
}));
vi.mock('react-native', () => ({ Platform: host.platform }));
vi.mock('expo-modules-core', () => ({ requireOptionalNativeModule: () => host }));

afterEach(() => {
  host.platform.isTV = false;
  host.platform.OS = 'android';
  vi.clearAllMocks();
});

it('normalizes a signed source and exposes status, control and teardown', async () => {
  const module = getMuxSpatialModule()!;
  host.addListener.mockReturnValue({ remove: host.remove });
  const listener = vi.fn();
  const off = module.subscribe(listener);
  await module.open('spatial1', { playbackId: ' movie ', playbackToken: 'signed' });
  expect(host.openSpatialPlayer).toHaveBeenCalledWith('spatial1', {
    playbackId: 'movie', sourceId: 'spatial1', playbackToken: 'signed', renditionOrder: 'default',
  });
  await module.command('spatial1', 'seekTo', 12);
  expect(host.spatialCommand).toHaveBeenCalledWith('spatial1', 'seekTo', 12);
  expect(host.addListener).toHaveBeenCalledWith('onSpatialUpdate', listener);
  off();
  expect(host.remove).toHaveBeenCalledOnce();
});
it('never opens a protected texture', async () => {
  await expect(getMuxSpatialModule()!.open('asset', {
    playbackId: 'movie', drmToken: 'protected', playbackToken: 'signed',
  })).rejects.toThrow(/secure/);
  expect(host.openSpatialPlayer).not.toHaveBeenCalled();
});
it('keeps TV and web off the native Mux texture path', () => {
  host.platform.isTV = true;
  expect(getMuxSpatialModule()).toBeNull();
  host.platform.isTV = false;
  host.platform.OS = 'web';
  expect(getMuxSpatialModule()).toBeNull();
});

it('configures headless iOS audio before attaching a video output and respects existing audio capture', async () => {
  const fs = await import('node:fs');
  const source = fs.readFileSync(new URL('../ios/MuxSpatialSessions.swift', import.meta.url), 'utf8');
  const start = source.slice(source.indexOf('func start()'), source.indexOf('MuxSpatialVideoFrames.attach'));
  expect(start).toContain('if audio.category == .soloAmbient');
  expect(start).toContain('audio.setCategory(.playback, mode: .moviePlayback, policy: .longFormVideo)');
  expect(start).toContain('try? audio.setCategory(.playback, mode: .moviePlayback)');
});
