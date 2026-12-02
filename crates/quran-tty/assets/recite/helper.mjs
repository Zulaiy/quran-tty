// quran-tty's recitation helper: listens to raw audio on stdin, says on stdout
// where in the Quran the reciter is and what mistakes it hears.
//
// It is a thin wrapper around Tilawa (https://github.com/yazinsai/tilawa,
// @tilawa/core, MIT), which does all the recognition, on this machine.
//
//   node helper.mjs --cache DIR [--tier lite|full] [--rate 16000]
//                   [--passage SURAH:FROM-TO] [--warm]
//
// stdin:  mono 16-bit little-endian PCM at --rate.
// stdout: one JSON object per line:
//   {"t":"progress","stage":"model","fraction":0.4}   while loading
//   {"t":"ready","model":"…","tier":"lite","backend":"…","supports":[…]}
//   {"t":"pos","state":"locked","surah":18,"ayah":10,"word":3,"ms":1900,"conf":0.9}
//   {"t":"chk","id":"…","state":"confirmed","cls":"skipped_passage","surah":18,"ayah":11,"word":1,"ms":33240}
//   {"t":"end","mistakes":2}                           after stdin closes
//   {"t":"err","msg":"…"}                              and exit code 1
import { createTilawa } from "@tilawa/core/node";

const args = process.argv.slice(2);
const flag = (name) => args.includes(`--${name}`);
const value = (name, fallback) => {
  const i = args.indexOf(`--${name}`);
  return i >= 0 && i + 1 < args.length ? args[i + 1] : fallback;
};
const out = (obj) => process.stdout.write(JSON.stringify(obj) + "\n");
const fail = (error) => {
  out({ t: "err", msg: String(error?.message ?? error) });
  process.exit(1);
};
process.on("uncaughtException", fail);
process.on("unhandledRejection", fail);

const rate = Number(value("rate", "16000"));
const tier = value("tier", "lite");
const cacheDir = value("cache", undefined);
if (!Number.isFinite(rate) || rate < 8000 || rate > 192000) fail(`bad --rate ${value("rate")}`);
if (tier !== "lite" && tier !== "full") fail(`bad --tier ${tier}`);

let passage = null;
const declared = value("passage", null);
if (declared) {
  const m = /^(\d+):(\d+)-(\d+)$/.exec(declared);
  if (!m) fail(`bad --passage ${declared}, expected SURAH:FROM-TO`);
  passage = { surah: Number(m[1]), fromAyah: Number(m[2]), toAyah: Number(m[3]) };
}

let lastProgress = "";
const tilawa = await createTilawa({
  tier,
  ...(cacheDir ? { cacheDir } : {}),
  onProgress: (p) => {
    // A line per whole percent at most.
    const key = `${p.stage}:${Math.floor((p.fraction ?? 0) * 100)}`;
    if (key !== lastProgress) {
      lastProgress = key;
      out({ t: "progress", stage: p.stage, fraction: p.fraction ?? 0 });
    }
  },
});

if (flag("warm")) {
  // Setup: the model is downloaded and loads. Nothing to listen to.
  out({ t: "ready", warm: true, tier });
  await tilawa.dispose();
  process.exit(0);
}

const session = passage ? tilawa.startMemorization(passage) : tilawa.startFreeRecitation();
let lastPos = "";
session.subscribe((e) => {
  if (e.type === "capabilities") {
    out({ t: "ready", model: e.modelVersion, tier: e.tier, backend: e.backend, supports: e.supported ?? [] });
  } else if (e.type === "position") {
    const best = e.observed?.[0];
    const w = best?.word;
    const key = `${e.state}:${w?.surah}:${w?.ayah}:${w?.word}`;
    if (key === lastPos) return; // only changes are news
    lastPos = key;
    out({ t: "pos", state: e.state, surah: w?.surah ?? 0, ayah: w?.ayah ?? 0, word: w?.word ?? 0, ms: Math.round(e.timeMs ?? 0), conf: best?.confidence ?? 0 });
  } else if (e.type === "checker") {
    const l = e.location ?? {};
    out({ t: "chk", id: e.id, state: e.state, cls: e.errorClass, surah: l.surah ?? 0, ayah: l.ayah ?? 0, word: l.word ?? 0, ms: Math.round(e.timeMs ?? 0) });
  }
});

// 16-bit samples can be split across reads: carry the odd byte.
let carry = null;
process.stdin.on("data", (chunk) => {
  let buf = carry ? Buffer.concat([carry, chunk]) : chunk;
  carry = null;
  if (buf.length % 2 === 1) {
    carry = buf.subarray(buf.length - 1);
    buf = buf.subarray(0, buf.length - 1);
  }
  if (buf.length === 0) return;
  const samples = new Float32Array(buf.length / 2);
  for (let i = 0; i < samples.length; i++) samples[i] = buf.readInt16LE(i * 2) / 32768;
  session.pushAudio(samples, rate).catch(fail);
});
process.stdin.on("end", async () => {
  try {
    await session.end();
    out({ t: "end", mistakes: session.mistakes().length });
    await tilawa.dispose();
    process.exit(0);
  } catch (error) {
    fail(error);
  }
});
process.stdin.on("error", fail);
