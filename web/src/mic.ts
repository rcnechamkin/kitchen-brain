// Talking instead of typing. The phone records, turns it into a plain 16 kHz WAV, and the home's own speech service writes
// the words down; the recording goes nowhere else and isn't kept. No drawing here (composer.ts).
import { kern, turnedDown } from "./kern";

export const mic = {
  state: "off" as "off" | "starting" | "on" | "writing",
  since: 0,
  /** How loud it is now, 0 to 1. */
  level: 0,
};
export const LONGEST_MS = 60_000;

let changed: () => void = () => {};
/** `fn` runs when the state changes, and about ten times a second while listening. */
export function onMic(fn: () => void): void {
  changed = fn;
}

export const micWorks = (): boolean => kern.listen && !!navigator.mediaDevices?.getUserMedia && typeof MediaRecorder === "function";

interface Take {
  stream: MediaStream;
  recorder: MediaRecorder;
  parts: Blob[];
  audio: AudioContext;
  beat: number;
}
let take: Take | null = null;
/** Goes up when a recording is dropped, so what was still on its way is ignored. */
let turn = 0;

function release(): void {
  if (!take) return;
  clearInterval(take.beat);
  for (const t of take.stream.getTracks()) t.stop(); // the phone's mic light goes out
  void take.audio.close().catch(() => {});
  take = null;
}
function set(state: (typeof mic)["state"]): void {
  mic.state = state;
  mic.level = 0;
  changed();
}

/** Start listening. Resolves to what to say when it can't. */
export async function listen(full: () => void): Promise<string | null> {
  if (mic.state !== "off") return null;
  const mine = ++turn;
  const audio = new AudioContext(); // made inside the tap: iPhones insist
  set("starting");
  try {
    const stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true } });
    if (mine !== turn) {
      for (const t of stream.getTracks()) t.stop();
      void audio.close();
      return null;
    }
    const recorder = new MediaRecorder(stream);
    const parts: Blob[] = [];
    recorder.ondataavailable = (event) => event.data.size && parts.push(event.data);
    const ear = audio.createAnalyser();
    ear.fftSize = 512;
    audio.createMediaStreamSource(stream).connect(ear);
    void audio.resume();
    const heard = new Float32Array(ear.fftSize);
    const beat = setInterval(() => {
      ear.getFloatTimeDomainData(heard);
      mic.level = Math.min(1, Math.sqrt(heard.reduce((sum, x) => sum + x * x, 0) / heard.length) * 8);
      changed();
      if (Date.now() - mic.since > LONGEST_MS) full();
    }, 100) as unknown as number;
    take = { stream, recorder, parts, audio, beat };
    recorder.start();
    mic.since = Date.now();
    set("on");
    return null;
  } catch (e) {
    void audio.close().catch(() => {});
    if (mine === turn) set("off");
    return (e as DOMException).name === "NotAllowedError" ? "The mic is blocked. Allow it in your phone's settings." : "Couldn't start the mic.";
  }
}

export function dropIt(): void {
  if (mic.state === "off") return;
  turn++;
  release();
  set("off");
}

/** Stop, and get the words. */
export async function finish(): Promise<{ words: string } | { said: string } | null> {
  if (mic.state !== "on" || !take) return null;
  const mine = turn;
  const { recorder, parts, audio } = take;
  set("writing");
  try {
    await new Promise<void>((done) => {
      recorder.onstop = () => done();
      recorder.stop();
    });
    const sound = await audio.decodeAudioData(await new Blob(parts, { type: recorder.mimeType }).arrayBuffer());
    release();
    const down = new OfflineAudioContext(1, Math.max(1, Math.ceil(sound.duration * 16_000)), 16_000);
    const source = down.createBufferSource();
    source.buffer = sound;
    source.connect(down.destination);
    source.start();
    const wav = toWav((await down.startRendering()).getChannelData(0));
    if (mine !== turn) return null;
    return await words(wav, () => mine === turn);
  } catch {
    return mine === turn ? { said: "Couldn't make that out. Try again." } : null;
  } finally {
    if (mine === turn) {
      release();
      set("off");
    }
  }
}

export async function words(wav: ArrayBuffer, wanted: () => boolean = () => true): Promise<{ words: string } | { said: string } | null> {
  const token = kern.token;
  try {
    const res = await fetch(kern.origin + "/api/v1/listen", {
      method: "POST",
      headers: { Authorization: "Bearer " + token, "X-Kern-Channel": "app", "Content-Type": "audio/wav" },
      body: wav,
      cache: "no-store",
      signal: AbortSignal.timeout(25_000),
    });
    if (!wanted() || token !== kern.token) return null;
    if (res.status === 401) turnedDown(token);
    const body = (await res.json().catch(() => ({}))) as { text?: string; code?: string };
    if (!res.ok) return { said: body.code === "kill_switch" ? "Gemmy is switched off." : "Couldn't make that out. Try again." };
    return body.text ? { words: body.text } : { said: "Didn't catch that." };
  } catch {
    return wanted() ? { said: "Couldn't reach Gemmy. Try again." } : null;
  }
}

/** Mono, 16 kHz, 16-bit. */
export function toWav(samples: Float32Array): ArrayBuffer {
  const out = new DataView(new ArrayBuffer(44 + samples.length * 2));
  const text = (at: number, s: string): void => [...s].forEach((c, i) => out.setUint8(at + i, c.charCodeAt(0)));
  text(0, "RIFF");
  out.setUint32(4, 36 + samples.length * 2, true);
  text(8, "WAVEfmt ");
  out.setUint32(16, 16, true);
  out.setUint16(20, 1, true);
  out.setUint16(22, 1, true);
  out.setUint32(24, 16_000, true);
  out.setUint32(28, 32_000, true);
  out.setUint16(32, 2, true);
  out.setUint16(34, 16, true);
  text(36, "data");
  out.setUint32(40, samples.length * 2, true);
  samples.forEach((s, i) => out.setInt16(44 + i * 2, Math.max(-1, Math.min(1, s)) * 32767, true));
  return out.buffer as ArrayBuffer;
}
