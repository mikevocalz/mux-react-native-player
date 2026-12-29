import { describe, expect, it, vi } from 'vitest';
import { createYouTubeGatewayClient } from '../src/providers/youtube';

describe('authorized media gateway client', () => {
  it('keeps credentials in headers, not in URLs', () => {
    const client = createYouTubeGatewayClient({ backendUrl: 'https://gateway.example', getToken: () => 'secret' });
    expect(client.playableRequest('abcdefghijk', '720')).toEqual({
      uri: 'https://gateway.example/stream/abcdefghijk?quality=720&audio_only=false',
      headers: { Authorization: 'Bearer secret' },
    });
  });
  it('rejects injected IDs and insecure gateways', () => {
    const client = createYouTubeGatewayClient({ backendUrl: 'https://gateway.example', getToken: () => 'secret' });
    expect(() => client.playableRequest('../whatever')).toThrow();
    expect(() => createYouTubeGatewayClient({ backendUrl: 'http://gateway.example', getToken: () => 'secret' })).toThrow();
  });
  it('encodes search values and surfaces HTTP errors', async () => {
    const fetcher = vi.fn<typeof fetch>().mockResolvedValue(new Response('{}', {status: 429}));
    const client = createYouTubeGatewayClient({ backendUrl: 'https://gateway.example/', getToken: () => 'secret', fetcher });
    await expect(client.search('a & b')).rejects.toThrow('429');
    expect(fetcher.mock.calls[0]?.[0]).toBe('https://gateway.example/search?q=a%20%26%20b');
  });
});
