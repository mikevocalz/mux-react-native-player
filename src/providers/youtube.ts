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
export type GatewayPlaylist = {
  id: string;
  title: string;
  entries: GatewayVideo[];
};
/** Absolute stream URL signed for one video and format; carries no bearer token. */
export type GatewayStreamTicket = {
  uri: string;
  /** Unix seconds after which the gateway refuses the URL. */
  expires: number;
};
export type GatewayPlayableRequest = {
  uri: string;
  headers: Record<string, string>;
};

const videoId = /^[A-Za-z0-9_-]{11}$/;
/** Public playlist kinds the gateway accepts: PL, UU, OL, RD; 13 to 64 characters. */
const playlistId = /^(PL|UU|OL|RD)[A-Za-z0-9_-]{11,62}$/;

export function isGatewayPlaylistId(id: string): boolean {
  return playlistId.test(id);
}

const youTubeHosts = new Set(['youtube.com', 'www.youtube.com', 'm.youtube.com', 'music.youtube.com']);

/**
 * The playlist ID in a bare ID or an https youtube.com link with `list=`, such
 * as a share link (its `si=` and other parameters are ignored). Anything else is null.
 */
export function youTubePlaylistId(ref: string): string | null {
  const raw = ref.trim();
  if (playlistId.test(raw)) return raw;
  let url: URL;
  try {
    url = new URL(raw);
  } catch {
    return null;
  }
  if (url.protocol !== 'https:' || !youTubeHosts.has(url.hostname)) return null;
  const list = url.searchParams.get('list') ?? '';
  return playlistId.test(list) ? list : null;
}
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
    /** Lists an operator-approved playlist, given its ID or youtube.com link; listing admits its entries for streaming. */
    playlist(ref: string, signal?: AbortSignal) {
      const id = youTubePlaylistId(ref);
      if (!id) throw new Error('Invalid playlist ID.');
      return json<GatewayPlaylist>(`/playlist/${id}`, signal);
    },
    /** For players that cannot send headers: a short-lived signed stream URL. */
    async streamTicket(id: string, quality: GatewayQuality = 'auto', audioOnly = false,
      signal?: AbortSignal): Promise<GatewayStreamTicket> {
      assertId(id);
      if (!qualities.has(quality)) throw new Error('Invalid quality.');
      const ticket = await json<{ path: string; expires: number }>(
        `/ticket/${id}?quality=${quality}&audio_only=${audioOnly}`, signal);
      if (!ticket.path.startsWith(`/stream/${id}?`)) throw new Error('Unexpected ticket path.');
      return { uri: root + ticket.path, expires: ticket.expires };
    },
    playableRequest(id: string, quality: GatewayQuality = 'auto', audioOnly = false): GatewayPlayableRequest {
      assertId(id);
      if (!qualities.has(quality)) throw new Error('Invalid quality.');
      return { uri: `${root}/stream/${id}?quality=${quality}&audio_only=${audioOnly}`, headers: headers() };
    },
  };
}
