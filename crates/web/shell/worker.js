import init, {mount, start} from "./player.js";

let player, size, hidden, failed = false, showStats = false;
let settings, audio, nextVoice = 1;
const voices = new Set();
const progress = (value, text) => postMessage({kind:"progress", value, text});
const error = reason => {
    if (failed) return;
    failed = true;
    console.error(reason);
    postMessage({kind:"error", reason:reason?.message || String(reason)});
};
self.addEventListener("unhandledrejection", e => error(e.reason));

self.astraeGpuError = message => error(new Error("WebGPU · " + message));
self.astraeCursor = icon => postMessage({kind:"cursor", icon});
self.astraeFullscreen = on => postMessage({kind:"fullscreen", on});
self.astraePreference = key => typeof settings[key] === "string" ? settings[key] : undefined;
self.astraeSavePreference = (key,value) => {
    settings[key] = value;
    postMessage({kind:"preference", key, value});
};
self.astraeReadBytes = key => {
    if (!settings[key]) return undefined;
    try {
        const data = atob(settings[key]);
        const bytes = new Uint8Array(data.length);
        for (let i=0; i<data.length; i++) bytes[i] = data.charCodeAt(i);
        return bytes;
    } catch { return new Uint8Array(); }
};
self.astraeSaveBytes = (key, bytes) => {
    let data = "";
    for (let i=0; i<bytes.length; i+=16384) {
        data += String.fromCharCode(...bytes.subarray(i,i+16384));
    }
    self.astraeSavePreference(key, btoa(data));
};
self.astraeSound = (op, id, path, value, speed, loop) => {
    if (op === "finished") return voices.has(id) ? 0 : 1;
    const url = path && audio[path.replaceAll("\\", "/").replace(/^\/assets\//, "")];
    if (op === "play" || op === "preload") {
        if (!url) return 0;
        if (op === "play") { id = nextVoice++; voices.add(id); }
    } else if (!voices.has(id)) return 0;
    if (op === "stop") voices.delete(id);
    postMessage({kind:"audio", op, id, url, value, speed, loop});
    return id;
};

async function load(chunks, aliases, wasm, report) {
    let index = 0, loaded = 0;
    const total = chunks.reduce((n,c) => n + c.size, 0);
    async function next() {
        while (!failed && index < chunks.length) {
            const chunk = chunks[index++];
            const response = await fetch(chunk.name);
            if (!response.ok) throw new Error("Не удалось загрузить ресурсы · HTTP " + response.status + "\n" + chunk.name);
            const stream = response.body.pipeThrough(new DecompressionStream("gzip"));
            const bytes = new Uint8Array(await new Response(stream).arrayBuffer());
            await wasm;
            let offset = 0;
            for (const [path,length] of chunk.files) {
                if (!Number.isSafeInteger(length) || length < 0 || offset + length > bytes.length) {
                    throw new Error("Повреждён пакет ресурсов · " + path);
                }
                const view = bytes.subarray(offset, offset + length);
                mount("/assets/" + path, view);
                if (Object.hasOwn(aliases, path)) {
                    for (const alias of aliases[path]) mount("/assets/" + alias, view);
                }
                offset += length;
            }
            if (offset !== bytes.length) throw new Error("Неверный размер пакета " + chunk.name);
            loaded += chunk.size;
            report(loaded / total);
        }
    }
    await Promise.all([wasm, ...Array.from({length:4}, next)]);
}

async function launch(data) {
    if (!navigator.gpu) throw new Error("Браузер не поддерживает WebGPU в рабочих потоках.");
    const {info, surface} = data;
    size = data.size;
    settings = data.settings;
    audio = info.data.audio;
    hidden = data.hidden;
    showStats = data.showStats;
    progress(4, "Загрузка плеера");
    const {chunks, aliases = {}, menu_chunks} = info.data;
    // Only an opted-in custom game can run before the last mount. A direct
    // scene launch needs all its dependencies before creating the renderer.
    const split = info.menu && info.game ? (menu_chunks ?? chunks.length) : chunks.length;
    const later = chunks.slice(split);
    await load(chunks.slice(0, split), aliases, init(), ratio =>
        progress(5 + 85 * ratio, later.length ? "Загрузка меню" : "Загрузка ресурсов"));
    progress(92, "Подготовка сцены");
    [surface.width, surface.height] = size;
    player = await start(surface, info.scene, info.menu);
    progress(99, "Первый кадр");
    if (later.length) player.asset_progress(0);
    schedule();
    if (later.length) {
        await load(later, aliases, Promise.resolve(), ratio =>
            player.asset_progress(Math.min(99, Math.floor(100 * ratio))));
        player.asset_progress(100);
    }
}

let scheduled = false, ready = false;
let last = 0, elapsed = 0, cpu = 0;
const intervals = [];
function schedule() {
    if (scheduled || hidden || !player || failed) return;
    scheduled = true;
    self.requestAnimationFrame(frame);
}

function frame(time) {
    scheduled = false;
    if (failed || hidden) return;
    try {
        if (size) { player.resize(...size); size = null; }
        const startTime = showStats ? performance.now() : 0;
        if (!player.frame(time)) {
            postMessage({kind:"exit"});
            return;
        }
        if (showStats && last) {
            cpu += performance.now() - startTime;
            elapsed += time - last;
            intervals.push(time - last);
            if (elapsed >= 1000) {
                const n = intervals.length;
                intervals.sort((a,b) => a-b);
                postMessage({kind:"stats", state:player.state(), frames:n, elapsed,
                    fps:n*1000/elapsed, cpu:cpu/n, p50:intervals[Math.round((n-1)*.5)],
                    p95:intervals[Math.round((n-1)*.95)], intervals});
                intervals.length = 0;
                elapsed = cpu = 0;
            }
        }
        last = time;
        if (!ready) { ready = true; postMessage({kind:"ready"}); }
        schedule();
    } catch (e) { error(e); }
}

self.onmessage = ({data}) => {
    try {
        const {kind, args} = data;
        if (kind === "init") launch(data).catch(error);
        else if (kind === "ended") voices.delete(args[0]);
        else if (kind === "resize") size = args;
        else if (kind === "hidden") {
            hidden = args[0];
            last = elapsed = cpu = 0;
            intervals.length = 0;
            player?.blur();
            schedule();
        } else if (player && !failed) {
            switch (kind) {
                case "key": case "text": case "pointer": case "button":
                case "wheel": case "blur": case "fullscreen":
                    player[kind](...args);
            }
        }
    } catch (e) { error(e); }
};
