// AudioContext lives on the page, where a user gesture can unlock playback.
// Keep offsets across pauses. BufferSource.loop keeps loop boundaries sample-accurate.
export function mixer(ended) {
    const buffers = new Map(), voices = new Map();
    let context, unlocked = false;

    function unlock() {
        if (!window.AudioContext) return;
        context ??= new AudioContext({latencyHint: "interactive"});
        unlocked = true;
        if (context.state !== "running" && !document.hidden) {
            context.resume().catch(error => console.warn(error));
        }
    }

    function load(url) {
        if (!context) return;
        let promise = buffers.get(url);
        if (!promise) {
            promise = fetch(url).then(response => {
                if (!response.ok) throw new Error("Audio HTTP " + response.status);
                return response.arrayBuffer();
            }).then(bytes => context.decodeAudioData(bytes));
            promise.catch(() => buffers.delete(url));
        }
        buffers.delete(url);
        buffers.set(url, promise);
        if (buffers.size > 32) buffers.delete(buffers.keys().next().value);
        return promise;
    }

    function pause(v) {
        if (!v.node) return;
        v.offset += (context.currentTime - v.start) * v.speed;
        v.node.onended = null;
        v.node.stop();
        v.node.disconnect();
        v.node = null;
    }

    function finish(id) {
        const v = voices.get(id);
        if (v) {
            pause(v);
            v.gain.disconnect();
            voices.delete(id);
        }
        ended(id);
    }

    function resume(id, v) {
        if (!v.buffer || v.node || v.paused || !voices.has(id)) return;
        if (!v.loop && v.offset >= v.buffer.duration) return finish(id);
        const node = context.createBufferSource();
        node.buffer = v.buffer;
        node.playbackRate.value = v.speed;
        node.loop = v.loop;
        node.connect(v.gain);
        node.onended = () => { if (node === v.node) finish(id); };
        v.start = context.currentTime;
        v.node = node;
        node.start(0, v.offset % v.buffer.duration);
    }

    function command({op, id, url, value, speed, loop}) {
        if (!window.AudioContext) { if (id) ended(id); return; }
        if (op === "preload") {
            if (context) load(url).catch(error => console.warn(error));
            return;
        }
        if (op === "play") {
            context ??= new AudioContext({latencyHint: "interactive"});
            const gain = context.createGain();
            gain.gain.value = value;
            gain.connect(context.destination);
            const v = {gain, speed, loop, offset: 0};
            voices.set(id, v);
            load(url).then(buffer => {
                v.buffer = buffer;
                resume(id, v);
            }).catch(error => {
                console.warn("Audio unavailable", url, error);
                finish(id);
            });
            return;
        }
        const v = voices.get(id);
        if (!v) return;
        switch (op) {
            case "stop": finish(id); break;
            case "pause": v.paused = true; pause(v); break;
            case "resume": v.paused = false; resume(id, v); break;
            case "gain": v.gain.gain.setTargetAtTime(value, context.currentTime, 0.008); break;
            case "speed":
                if (v.node) {
                    v.offset += (context.currentTime - v.start) * v.speed;
                    v.start = context.currentTime;
                    v.node.playbackRate.value = value;
                }
                v.speed = value;
                break;
        }
    }

    return {
        unlock, command,
        visibility() {
            if (!context || !unlocked) return;
            if (document.hidden) context.suspend().catch(console.warn);
            else unlock();
        },
        close() {
            for (const v of voices.values()) pause(v);
            voices.clear();
            buffers.clear();
            context?.close().catch(console.warn);
        }
    };
}
