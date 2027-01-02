import {mixer} from "./audio.js";

const canvas = document.getElementById("game");
const load = document.getElementById("load");
const retry = document.getElementById("retry");
const message = document.getElementById("message");
const title = document.getElementById("title");
const progress = document.querySelector("progress");
const status = document.querySelector("[role=status]");
const stats = document.getElementById("stats");
const options = new URLSearchParams(location.search);
const showStats = options.get("stats") === "1";
let worker, active = false, closed = false;
const send = (kind, ...args) => { if (!closed) worker?.postMessage({kind, args}); };
const audio = mixer(id => send("ended", id));
retry.onclick = () => location.reload();

function finish(reason) {
    if (closed) return;
    closed = true;
    active = false;
    worker?.terminate();
    audio.close();
    canvas.style.visibility = "hidden";
    load.hidden = retry.hidden = false;
    progress.hidden = document.querySelector("footer").hidden = stats.hidden = true;
    message.hidden = false;
    message.textContent = reason || "Игра завершена";
    if (!reason) retry.textContent = "Запустить снова";
}

function update(value, text) {
    progress.value = Math.round(value);
    status.textContent = text;
    document.querySelector("output").textContent = progress.value + "%";
}

async function fullscreen(on) {
    try {
        if (on && !document.fullscreenElement) await document.documentElement.requestFullscreen();
        if (!on && document.fullscreenElement) await document.exitFullscreen();
    } catch (error) { console.warn(error); }
    send("fullscreen", !!document.fullscreenElement);
}

async function boot() {
    if (!isSecureContext) throw new Error("Для запуска WebGPU откройте игру через HTTPS или localhost.");
    if (!navigator.gpu || !canvas.transferControlToOffscreen || !window.DecompressionStream) {
        throw new Error("Нужен браузер с WebGPU, OffscreenCanvas и поддержкой gzip. Проверьте аппаратное ускорение.");
    }
    const response = await fetch("./game.json", {cache: "no-cache"});
    if (!response.ok) throw new Error("Не найден game.json");
    const info = await response.json();
    title.textContent = document.title = info.title;
    canvas.setAttribute("aria-label", info.title);
    const storageKey = "astrae:" + new URL(".", location.href).pathname + ":" + (info.game || info.title);
    let settings = {};
    try {
        const saved = JSON.parse(localStorage.getItem(storageKey));
        if (saved && typeof saved === "object" && !Array.isArray(saved)) settings = saved;
    } catch {}
    // A user can opt into a larger HiDPI budget or reduce fill rate on a slow device.
    const quality = Math.min(2, Math.max(0.5, Number(options.get("scale")) || 1));
    let rect, width, height, dpi;
    const resize = () => {
        rect = canvas.getBoundingClientRect();
        // Respect the project's render budget on HiDPI and ultrawide screens.
        const scale = Math.min(devicePixelRatio, 8192 / Math.max(1, rect.width, rect.height),
            quality * Math.sqrt(info.width * info.height / Math.max(1, rect.width * rect.height)));
        width = Math.max(1, Math.round(rect.width * scale));
        height = Math.max(1, Math.round(rect.height * scale));
        dpi = Math.max(1, scale);
        if (worker) send("resize", width, height, dpi);
        else { canvas.width = width; canvas.height = height; }
    };
    resize();
    const surface = canvas.transferControlToOffscreen();
    worker = new Worker(new URL("./worker.js", import.meta.url), {type:"module"});
    worker.onerror = e => finish(e.message || "Ошибка загрузки веб-плеера. Проверьте файлы и настройки HTTP-сервера.");
    worker.onmessage = ({data}) => {
        if (closed) return;
        switch (data.kind) {
            case "progress": update(data.value, data.text); break;
            case "ready":
                load.hidden = true;
                active = true;
                canvas.focus({preventScroll:true});
                send("fullscreen", !!document.fullscreenElement);
                break;
            case "exit": finish(); break;
            case "error": finish(data.reason); break;
            case "cursor": canvas.style.cursor = data.icon; break;
            case "audio": audio.command(data); break;
            case "fullscreen": fullscreen(data.on); break;
            case "preference":
                settings[data.key] = data.value;
                try { localStorage.setItem(storageKey, JSON.stringify(settings)); } catch {}
                break;
            case "stats":
                stats.hidden = !showStats;
                window.astraeStats = data;
                stats.textContent = data.fps.toFixed(1) + " FPS   " + width + " × " + height +
                    "\nP50 " + data.p50.toFixed(1) + " ms   P95 " + data.p95.toFixed(1) +
                    " ms\n" + data.state;
                break;
        }
    };
    worker.postMessage({kind:"init", info, surface, settings, size:[width,height,dpi], hidden:document.hidden, showStats}, [surface]);
    window.addEventListener("resize", resize);
    document.addEventListener("fullscreenchange", () => send("fullscreen", !!document.fullscreenElement));
    document.addEventListener("visibilitychange", () => {
        send("hidden", document.hidden);
        audio.visibility();
    });
    window.addEventListener("blur", () => send("blur"));
    canvas.addEventListener("contextmenu", e => e.preventDefault());
    canvas.addEventListener("pointerdown", e => {
        audio.unlock();
        if (!active) return;
        canvas.focus({preventScroll:true});
        canvas.setPointerCapture(e.pointerId);
        send("button", e.button, true, ...xy(e));
    });
    canvas.addEventListener("pointermove", e => {
        if (active) send("pointer", ...xy(e), e.movementX * width/rect.width, e.movementY * height/rect.height);
    });
    canvas.addEventListener("pointerup", e => {
        if (active) send("button", e.button, false, ...xy(e));
    });
    canvas.addEventListener("pointercancel", () => send("blur"));
    function xy(e) {
        return [(e.clientX - rect.left) * width/rect.width, (e.clientY - rect.top) * height/rect.height];
    }
    canvas.addEventListener("wheel", e => {
        if (e.ctrlKey) return;
        e.preventDefault();
        if (active) send("wheel", -e.deltaY * (e.deltaMode === 1 ? 40 : e.deltaMode === 2 ? height : 1));
    }, {passive:false});
    for (const event of ["keydown", "keyup"]) {
        window.addEventListener(event, e => {
            const down = event === "keydown";
            if (closed || e.metaKey || e.altKey || (e.ctrlKey && !e.code.startsWith("Control") && down)) return;
            if (down) audio.unlock();
            if (!active || e.code === "F11" || e.code === "F5" || e.code === "F12") return;
            if (["Space", "Tab", "F6", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"].includes(e.code)) e.preventDefault();
            send("key", e.code, down);
            if (down && e.key.length === 1) send("text", e.key);
        });
    }
}
boot().catch(error => finish(error.message));
