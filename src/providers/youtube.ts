/** Client for an independently deployed authorized media gateway.
 *  Native playback attachment is intentionally separate from discovery.
 */
export type GatewayQuality = 'auto' | '360' | '480' | '720' | '1080';
export type GatewayVideo = {
  id: string;
  title: string;
  channel: string;
  duration?: number | null;
  thumbnail?: string | null;
  description?: string | null;
};
export type GatewayPlayableRequest = {
  uri: string;
  headers: Record<string, string>;
};

const videoId = /^[A-Za-z0-9_-]{11}$/;
const qualities = new Set<GatewayQuality>(['auto', '360', '480', '720', '1080']);

export function createYouTubeGatewayClient(config: {
  backendUrl: string;
  getToken: () => string;
  fetcher?: typeof fetch;
}) {
  const base = new URL(config.backendUrl);
  if (base.protocol !== 'https:' && !(base.protocol === 'http:' &&
      ['localhost', '127.0.0.1', '10.0.2.2', '[::1]'].includes(base.hostname))) {
    throw new Error('Use HTTPS except for local development.');
  }
  if (base.username || base.password || base.search || base.hash) {
    throw new Error('Invalid gateway base URL.');
  }
  const root = base.toString().replace(/\/$/, '');
  const fetcher = config.fetcher ?? fetch;
  function headers(): Record<string, string> {
    const token = config.getToken();
    if (!token || /[\r\n]/.test(token)) throw new Error('Invalid gateway token.');
    return { Authorization: `Bearer ${token}` };
  }
  function assertId(id: string) {
    if (!videoId.test(id)) throw new Error('Invalid video ID.');
  }
  async function json<T>(path: string, signal?: AbortSignal): Promise<T> {
    const response = await fetcher(root + path, { headers: headers(), signal });
    if (!response.ok) throw new Error(`Gateway request failed (${response.status})`);
    return (await response.json()) as T;
  }
  return {
    search(q: string, signal?: AbortSignal) {
      const trimmed = q.trim();
      if (!trimmed || trimmed.length > 200) throw new Error('Invalid search query.');
      return json<GatewayVideo[]>(`/search?q=${encodeURIComponent(trimmed)}`, signal);
    },
    video(id: string, signal?: AbortSignal) {
      assertId(id);
      return json<GatewayVideo>(`/video/${id}`, signal);
    },
    playableRequest(id: string, quality: GatewayQuality = 'auto', audioOnly = false): GatewayPlayableRequest {
      assertId(id);
      if (!qualities.has(quality)) throw new Error('Invalid quality.');
      return { uri: `${root}/stream/${id}?quality=${quality}&audio_only=${audioOnly}`, headers: headers() };
    },
  };
}
