// Run with Playwright installed, against a disposable --features sfu server:
// MEET_URL=http://127.0.0.1:8090 node crates/hagency-meet-wasm/tests/meeting.mjs
import assert from "node:assert/strict";
import { chromium } from "playwright";

const origin = process.env.MEET_URL || "http://127.0.0.1:8090";
const passcode = "837245";
const response = await fetch(origin + "/api/v1/meetings", {
    method: "POST", headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ title: "WebGL2 合作会议", host_display_name: "Alice", passcode,
        guest_join_policy: "passcode_direct" }),
});
assert.equal(response.status, 200);
const { meeting_code: code } = await response.json();
const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
    args: ["--enable-unsafe-swiftshader", "--use-fake-ui-for-media-stream",
        "--use-fake-device-for-media-stream", "--disable-background-timer-throttling"],
});
const failures = [];
const pages = [];

// Click the canvas at the location of Makepad's accessibility node.
async function pressNode(page, node) {
    const box = await node.boundingBox();
    assert(box && box.width > 0 && box.height > 0, "missing Makepad control");
    await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
}

async function type(page, placeholder, text) {
    await pressNode(page, page.getByPlaceholder(placeholder));
    await page.waitForFunction(placeholder => document.activeElement.placeholder === placeholder, placeholder);
    if (text === passcode) await page.keyboard.type(text);
    else await page.keyboard.insertText(text);
}

async function open(name) {
    const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    const page = await context.newPage();
    pages.push(page);
    page.on("pageerror", error => failures.push(String(error)));
    page.on("console", msg => {
        if (msg.type() === "error" || /GL_INVALID|WebGL: INVALID/.test(msg.text())) failures.push(msg.text());
    });
    await page.addInitScript(() => {
        window.rejections = [];
        window.addEventListener("unhandledrejection", e => window.rejections.push(String(e.reason)));
    });
    await page.goto(origin + "/j/" + code + "?simcam=1&simscreen=1");
    await page.waitForFunction(() => document.body.innerText.includes("WebGL2 合作会议"));
    // Observe real uploads without changing the boot script, signaling or media.
    await page.evaluate(async () => {
        const url = performance.getEntriesByType("resource").find(r => r.name.includes("/host/meet_wasm_host.js")).name;
        const { MeetWasmWebGL } = await import(url);
        const upload = MeetWasmWebGL.prototype.uploadRTC;
        window.framesByKey = {};
        MeetWasmWebGL.prototype.uploadRTC = function (p) {
            upload.call(this, p);
            window.meet = this;
            if (p.texture && this.gl.isTexture(p.texture))
                framesByKey[p.key] = (framesByKey[p.key] || 0) + 1;
        };
    });
    const png = await page.locator("canvas.full_canvas").screenshot();
    const colors = await page.evaluate(async bytes => {
        const bitmap = await createImageBitmap(new Blob([bytes], { type: "image/png" }));
        const ctx = new OffscreenCanvas(96, 64).getContext("2d");
        ctx.drawImage(bitmap, 0, 0, 96, 64);
        return new Set(new Uint32Array(ctx.getImageData(0, 0, 96, 64).data.buffer)).size;
    }, new Uint8Array(png));
    assert(colors > 24, "blank WebGL lobby");
    await type(page, "输入您的参会昵称", name);
    await type(page, "输入 6 位入会密码", passcode);
    const back = await page.getByRole("button", { name: "返回", exact: true }).boundingBox();
    const join = page.getByRole("button", { name: "加入会议", exact: true });
    const submit = await join.boundingBox();
    assert(back && submit && back.y < submit.y && submit.width > 260, "lobby back/header and full-width join");
    await pressNode(page, page.getByRole("checkbox", { name: "入会时开启摄像头", exact: true }));
    await page.waitForFunction(() => framesByKey.local >= 2);
    await pressNode(page, join);
    await page.waitForFunction(() => meet.transport.rtc?.pc.connectionState === "connected");
    const peer = await page.evaluate(() => meet.transport.self);
    assert(peer);
    console.log(name, "connected", colors, "sampled canvas colors");
    return { page, peer };
}

async function received(page, key) {
    await page.waitForFunction(key => framesByKey[key] >= 3, key);
    assert(await page.evaluate(key => {
        const player = [...meet.rtcPlayers.values()].find(p => p.key === key);
        return meet.gl instanceof WebGL2RenderingContext && player.video.videoWidth > 0 &&
            player.texture === meet.textures[player.texture_id] && meet.gl.isTexture(player.texture);
    }, key));
}

try {
    const alice = await open("Alice");
    const bob = await open("Bob");
    assert.notEqual(alice.peer, bob.peer);
    await Promise.all([received(alice.page, bob.peer), received(bob.page, alice.peer)]);
    for (const page of pages) {
        await page.waitForFunction(() => document.body.innerText.includes("成员(2)") && meet.transport.peers.size === 2);
        await page.mouse.click(890, 752);
        await page.waitForFunction(() => document.body.innerText.includes("会中聊天"));
    }
    console.log("both remote cameras and rosters OK");
    // Exercise the real copy command without modifying the developer's clipboard.
    await alice.page.evaluate(() => {
        Object.defineProperty(navigator.clipboard, "writeText", {
            value: async text => { window.copiedInvite = text; },
        });
    });
    await pressNode(alice.page, alice.page.getByRole("button", { name: "邀请", exact: true }));
    await alice.page.waitForFunction(pin => window.copiedInvite?.includes("会议密码：" + pin)
        && window.copiedInvite.includes("Passcode: " + pin), passcode);
    console.log("bilingual guest invite OK");
    for (const [sender, receiver, message] of [[alice, bob, "成都你好"], [bob, alice, "Hello Alice"]]) {
        await type(sender.page, "发送消息", message);
        await sender.page.mouse.click(1230, 682);
        await receiver.page.waitForFunction(text => document.body.innerText.includes(text), message);
    }
    console.log("bidirectional chat OK");
    await alice.page.mouse.click(441, 755);
    await received(bob.page, alice.peer + "-screen");
    console.log("remote screen OK");
    const press = (page, label) => pressNode(page, page.getByText(label, { exact: true }).first());
    await press(bob.page, "共享屏幕");
    await press(alice.page, "同意让出");
    await bob.page.waitForFunction(() => document.body.innerText.includes("点击开始共享屏幕"));
    assert.equal(await bob.page.evaluate(() => !!meet.transport.local.screen), false);
    await press(bob.page, "选择屏幕");
    await received(alice.page, bob.peer + "-screen");
    await alice.page.waitForFunction(() => !meet.transport.local.screen);
    console.log("takeover with fresh gesture OK");
    for (const page of pages) {
        const state = await page.evaluate(() => ({
            gl: meet.gl.getError(), rejections, framesByKey,
            connected: meet.transport.rtc.pc.connectionState,
        }));
        console.log(state);
        assert.equal(state.gl, 0);
        assert.deepEqual(state.rejections, []);
        assert.equal(state.connected, "connected");
    }
    // A refresh must recover the existing guest session without a second PIN.
    await bob.page.reload();
    await bob.page.waitForFunction(() => document.body.innerText.includes("成员(2)") &&
        document.body.innerText.includes("Alice"));
    assert.deepEqual(await bob.page.evaluate(() => window.rejections), []);
    console.log("guest resume OK");
    assert.deepEqual(failures, []);
    console.log("screen, WebGL2, page errors and rejections OK");
} catch (e) {
    console.error(failures.slice(0, 5));
    for (const page of pages) {
        console.error(await page.evaluate(() => [document.body.innerText, window.framesByKey, window.meet?.transport.rtc?.pc.connectionState]));
    }
    throw e;
} finally {
    await browser.close();
}
