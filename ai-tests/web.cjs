// Optional end-to-end check for the standard player. No browser dependencies in the exporter.
// Run against an already served, local Astrae sample project.
const {chromium} = require("playwright-core");
const fs = require("node:fs");
const assert = require("node:assert/strict");
const path = require("node:path");
const {gzipSync} = require("node:zlib");

// Reuse the exported player, replacing only its data with the same small room
// used by the desktop collision test. No second build or changes to the project.
async function roomControls(browser, url) {
    const page = await browser.newPage({viewport:{width:1280, height:720}});
    const room = fs.readFileSync(path.join(__dirname,"room","room.json"));
    const packet = gzipSync(room);
    const chunk = {name:"room.bin",size:packet.length,files:[["room.json", room.length]]};
    await page.route("**/game.json", route => route.fulfill({json:{
        title:"Room", width:1280, height:720, scene:"room.json", menu:false,
        data:{chunks:[chunk],audio:{}}
    }}));
    await page.route("**/room.bin", route => route.fulfill({
        body:packet, contentType:"application/octet-stream"
    }));
    await page.goto(url.href);
    const reach = async z => {
        await page.waitForFunction(limit => !document.querySelector("#message").hidden ||
            Number(window.astraeStats?.state.split(" ")[3]) < limit, z, {timeout:12000});
        assert.equal(await page.locator("#message").textContent(), "");
    };
    await reach(3);
    await page.keyboard.down("w");
    await reach(-1);
    await page.waitForTimeout(500);
    await page.keyboard.up("w");
    const blocked = await page.evaluate(() => Number(window.astraeStats.state.split(" ")[3]));
    assert.ok(blocked > -1.3, "The closed door must block the player");
    // The button is on the right wall at 85 degrees. Turn, push it, and turn back.
    await page.mouse.move(300,360);
    await page.mouse.down({button:"right"});
    await page.mouse.move(867,360,{steps:6});
    await page.keyboard.press("e",{delay:100});
    await page.mouse.move(300,360,{steps:6});
    await page.mouse.up({button:"right"});
    await page.waitForTimeout(1050);
    await page.keyboard.down("w");
    await reach(-3);
    await page.keyboard.up("w");
    console.log("Room interaction passed");
    await page.close();
}

async function failureScreens(browser, url) {
    // The loading overlay must give users an actionable error, including in
    // browsers where a GPU adapter is disabled.
    const unsupported = await browser.newPage();
    await unsupported.addInitScript(() => Object.defineProperty(navigator, "gpu", {value:undefined}));
    await unsupported.goto(url.href);
    await unsupported.locator("#message").waitFor({state:"visible"});
    assert.match(await unsupported.locator("#message").textContent(), /WebGPU/);
    assert.ok(await unsupported.locator("#retry").isVisible());
    await unsupported.close();

    const incomplete = await browser.newPage();
    await incomplete.route("**/assets-*.bin", r => r.fulfill({status:404}), {times:1});
    await incomplete.goto(url.href);
    await incomplete.locator("#message").waitFor({state:"visible"});
    assert.match(await incomplete.locator("#message").textContent(), /404/);
    await incomplete.locator("#retry").click();
    await incomplete.waitForFunction(() => window.astraeStats?.state.startsWith("Scene "));
    await incomplete.close();
}

async function verify() {
    const url = new URL(process.argv[2] || "http://127.0.0.1:8080/");
    assert.equal(url.protocol, "http:");
    assert.ok(["localhost", "127.0.0.1"].includes(url.hostname));
    url.searchParams.set("stats", "1");
    const browser = await chromium.launch({
        headless: true,
        executablePath: process.env.ASTRAE_CHROMIUM || undefined
    });
    try {
        const issues = [];
        const page = await browser.newPage({viewport:{width:1280, height:720}});
        page.on("pageerror", error => issues.push(error.message));
        page.on("console", entry => { if (entry.type() === "error") issues.push(entry.text()); });
        page.on("response", response => {
            if (response.status() >= 400) issues.push(response.url() + " " + response.status());
        });
        await page.goto(url.href);
        await page.waitForFunction(() => window.astraeStats || !document.querySelector("#message").hidden);
        const inspect = () => page.evaluate(() => ({
            ready:document.querySelector("#load").hidden,
            error:document.querySelector("#message").textContent, stats:window.astraeStats
        }));
        const first = await inspect();
        assert.ok(first.ready, first.error);
        assert.match(first.stats.state, /^Scene /);
        // Validate the shader modules in the browser compiler. Flat scenes don't
        // necessarily instantiate the PBR or SMAA pipelines in normal gameplay.
        const source = file => fs.readFileSync(path.join(__dirname, "../crates/render/src", file),"utf8");
        const shaders = {
            forward:["pbr/surface_uniform.wgsl","pbr.wgsl","pbr/surface.wgsl"].map(source).join("\n"),
            post:source("post.wgsl") + "\n" + source("reveal.wgsl"),
            smaa:source("smaa/smaa.wgsl"),
        };
        const errors = await page.evaluate(async shaders => {
            const adapter = await navigator.gpu.requestAdapter();
            const device = await adapter.requestDevice();
            const errors = [];
            for (const [label, code] of Object.entries(shaders)) {
                const {messages} = await device.createShaderModule({label, code}).getCompilationInfo();
                for (const m of messages) {
                    if (m.type === "error") errors.push(label + " " + m.lineNum + " " + m.message);
                }
            }
            device.destroy();
            return errors;
        }, shaders);
        assert.deepEqual(errors, []);
        await page.keyboard.down("w");
        await page.waitForFunction(before => window.astraeStats.state !== before, first.stats.state);
        await page.keyboard.up("w");
        await page.mouse.move(710, 305);
        await page.mouse.down({button:"right"});
        await page.mouse.move(682, 320, {steps:4});
        await page.mouse.up({button:"right"});
        await page.setViewportSize({width:960,height:640});
        await page.waitForFunction(() => document.querySelector("#stats").textContent.includes("960 × 640"));
        const last = await inspect();
        assert.ok(last.ready, last.error);
        assert.ok(last.stats.fps > 0);
        assert.deepEqual(issues, []);
        if (process.argv[3]) await page.screenshot({path:process.argv[3]});
        const {fps, p50, p95, state} = last.stats;
        console.log(JSON.stringify({fps,p50,p95,state}));
        await page.close();
        await roomControls(browser, url);
        await failureScreens(browser, url);
    } finally {
        await browser.close();
    }
}
verify().catch(error => {console.error(error); process.exitCode=1;});
