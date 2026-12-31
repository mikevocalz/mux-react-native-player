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
  it('lists only well-formed playlist IDs', async () => {
    const listing = { id: 'PLabcdefghijk', title: 'List', entries: [] };
    const fetcher = vi.fn<typeof fetch>().mockImplementation(async () => new Response(JSON.stringify(listing)));
    const client = createYouTubeGatewayClient({ backendUrl: 'https://gateway.example', getToken: () => 'secret', fetcher });
    expect(() => client.playlist('LLabcdefghijk')).toThrow('Invalid playlist ID.');
    expect(() => client.playlist('PLabc/../../x')).toThrow('Invalid playlist ID.');
    await expect(client.playlist('PLabcdefghijk')).resolves.toEqual(listing);
    await expect(
      client.playlist('https://youtube.com/playlist?list=PLlpcXC1Zp24ZElBgg2yAtSHADJlLJRk8G&si=JUPKjBG_fsGieQGV'),
    ).resolves.toEqual(listing);
    expect(fetcher.mock.calls[1]?.[0]).toBe('https://gateway.example/playlist/PLlpcXC1Zp24ZElBgg2yAtSHADJlLJRk8G');
    expect(() => client.playlist('http://youtube.com/playlist?list=PLabcdefghijk')).toThrow('Invalid playlist ID.');
    expect(() => client.playlist('https://youtube.com.evil.example/playlist?list=PLabcdefghijk')).toThrow('Invalid playlist ID.');
    expect(fetcher.mock.calls[0]?.[0]).toBe('https://gateway.example/playlist/PLabcdefghijk');
    expect(fetcher.mock.calls[0]?.[1]?.headers).toEqual({ Authorization: 'Bearer secret' });
  });
  it('turns a ticket into an absolute stream URL without the token', async () => {
    const path = '/stream/abcdefghijk?quality=auto&audio_only=false&expires=99&signature=' + 'a'.repeat(64);
    const fetcher = vi.fn<typeof fetch>()
      .mockResolvedValueOnce(new Response(JSON.stringify({ path, expires: 99 })))
      .mockResolvedValueOnce(new Response(JSON.stringify({ path: '/stream/zzzzzzzzzzz?x', expires: 99 })));
    const client = createYouTubeGatewayClient({ backendUrl: 'https://gateway.example', getToken: () => 'secret', fetcher });
    await expect(client.streamTicket('abcdefghijk')).resolves.toEqual({ uri: 'https://gateway.example' + path, expires: 99 });
    expect(fetcher.mock.calls[0]?.[0]).toBe('https://gateway.example/ticket/abcdefghijk?quality=auto&audio_only=false');
    await expect(client.streamTicket('abcdefghijk')).rejects.toThrow('Unexpected ticket path.');
  });
});
