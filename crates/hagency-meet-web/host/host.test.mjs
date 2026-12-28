import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import {
    MeetTransport,
    RegionalApi,
    RtcSession,
    labelSdp,
    networkQuality,
    screenEncoding,
    ScreenAdaptation,
} from "./rtc_transport.js";

// The generated Makepad runtime is staged at package time. Substitute only
// its base class for tests, without evaluating generated function bodies.
const source = readFileSync(new URL("./meet_wasm_host.js", import.meta.url), "utf8");
const shim = class WasmWebGL {
    network_http_dispatch(entry) {
        this.networkRequest = entry;
    }
    network_http_finish(entry) {
        entry.state = "done";
    }
    create_js_message_bridge() {
        this.msg_class = { FromWasmMsg: class {}, ToWasmMsg: class {} };
    }
    FromWasmPrepareVideoPlayback(args) {
        this.delegated = args;
    }
    update_video_textures() {}
    invalidate_texture_dependencies(tex) {
        tex._render_target_valid = false;
    }
    defer_allocation_check() {}
    clear_render_target_allocation() {}
    configure_texture_parameters(gl, target, nearest, cube) {
        assert.equal(target, gl.TEXTURE_2D);
        assert.equal(nearest, false);
        assert.equal(cube, false);
        gl.configured++;
    }
};
const moduleUrl = (text) => "data:text/javascript;base64," + Buffer.from(text).toString("base64");
const bridge = await import(
    moduleUrl(
        source
            .replace(
                "./makepad_platform/web_gl.js",
                moduleUrl('import assert from "node:assert/strict"; export ' + shim.toString()),
            )
            .replace("./rtc_transport.js", new URL("./rtc_transport.js", import.meta.url).href),
    )
);
const { MeetWasmWebGL, createMeetLoader, registerMeetMessages, COMMAND_ID, EVENT_ID } = bridge;

function liveId(name) {
    const seed = 0xd6e8_feb8_6659_fd93n;
    let x = seed;
    for (const byte of Buffer.from(name)) {
        x = BigInt.asUintN(64, x + BigInt(byte));
        for (let i = 0; i < 2; i++) x = BigInt.asUintN(64, (x ^ (x >> 32n)) * seed);
        x ^= x >> 32n;
    }
    x &= 0x0000_3fff_ffff_ffffn;
    return [Number(x & 0xffffffffn), Number(x >> 32n)];
}

test("LiveId 378947cbe and static single-field WasmDataU8 ABI", async () => {
    assert.doesNotMatch(source, /new Function|eval\(/);
    assert.deepEqual(COMMAND_ID, liveId("FromWasmMeetCommand"));
    assert.deepEqual(EVENT_ID, liveId("ToWasmMeetEvent"));
    // Optionally exercise Makepad's own readers and writers from a local checkout.
    const classes = process.env.MAKEPAD_ROOT
        ? await import(pathToFileURL(process.env.MAKEPAD_ROOT + "/libs/wasm_bridge/src/wasm_bridge.js"))
        : {
              FromWasmMsg: class {},
              ToWasmMsg: class {
                  reserve_u32(n) {
                      assert.equal(n, 6);
                  }
                  push_data_u8(bytes) {
                      this.app.u32[this.u32_offset++] = this.app.wasm_new_data_u8(bytes.length);
                      this.app.u32[this.u32_offset++] = bytes.length;
                      this.app.bytes.set(bytes, 512);
                  }
              },
          };
    registerMeetMessages(classes);
    const bytes = new Uint8Array(4096);
    const u32 = new Uint32Array(bytes.buffer);
    const cmd = { v: 1, cmd: "copy_text", text: "成都会议 🎙️ 🌎" };
    const payload = Buffer.from(JSON.stringify(cmd));
    const app = {
        bytes,
        u32,
        memory: { buffer: bytes.buffer },
        update_array_buffer_refs() {},
        wasm_new_msg_with_u64_capacity() {
            u32[16] = 100;
            return 64;
        },
        wasm_new_data_u8() {
            return 512;
        },
        clone_data_u8: ({ ptr, len }) => bytes.slice(ptr, ptr + len),
        free_data_u8(data) {
            assert.deepEqual(data, { ptr: 1024, len: payload.length, capacity: 256 });
            bytes.fill(0, 1024, 1280);
        },
        FromWasmMeetCommand(value) {
            this.received = value;
        },
    };
    bytes.set(payload, 1024);
    u32.set([4, 4, ...COMMAND_ID, 3, 1024, payload.length, 256]);
    const input = Object.assign(new classes.FromWasmMsg(app, 0), { app, u32_offset: 5 });
    if (input.dispatch_on_app) {
        input.u32_offset = 2;
        input.dispatch_on_app();
    } else input[COMMAND_ID[0]]();
    assert.deepEqual(app.received, cmd);
    assert.equal(input.u32_offset, 8);
    assert.equal(bytes[1024], 0);
    const output = Object.assign(new classes.ToWasmMsg(app), { app, u32_ptr: 16, u32_offset: 18 });
    for (const end of [4, 7]) {
        const start = output.u32_offset;
        output.ToWasmMeetEvent(new Uint8Array(payload));
        assert.deepEqual([...u32.slice(start, start + 6)], [...EVENT_ID, end, 512, payload.length, 0]);
        assert.equal(u32[17], end);
        assert.equal(Buffer.from(bytes.slice(512, 512 + payload.length)).toString(), JSON.stringify(cmd));
    }
    assert.equal(output.u32_offset, 30);
});

const origin = "https://meeting.hagency.org";
const code = "839204518";
const cn = "https://8.137.186.63",
    us = "https://us-west.meeting.hagency.org";
const response = (json, status = 200) => new Response(JSON.stringify(json), { status });
const stream = (...tracks) => ({
    getTracks: () => tracks,
    getVideoTracks: () => tracks.filter((t) => t.kind === "video"),
    getAudioTracks: () => tracks.filter((t) => t.kind === "audio"),
    addTrack: (track) => tracks.push(track),
});
function mediaTrack(kind) {
    return {
        kind,
        enabled: true,
        readyState: "live",
        stop() {
            this.readyState = "ended";
        },
    };
}
function environment() {
    const location = new URL(origin + "/j/" + code + "?pwd=attacker&lang=zh#pwd=second");
    const stored = new Map();
    const sockets = [];
    class Socket {
        constructor(url) {
            this.url = url.href;
            sockets.push(this);
            this.messages = [];
            this.readyState = 1;
        }
        send(s) {
            this.messages.push(JSON.parse(s));
        }
        close() {
            this.readyState = 3;
        }
    }
    return {
        location,
        history: {
            replaceState(_state, _title, url) {
                location.href = new URL(url, location);
            },
        },
        sessionStorage: {
            getItem: (k) => stored.get(k),
            setItem: (k, v) => stored.set(k, v),
            removeItem: (k) => stored.delete(k),
        },
        stored,
        sockets,
        WebSocket: Socket,
        fetch: async () => response({}, 404),
        navigator: { mediaDevices: {} },
        MediaStream: class {
            constructor(tracks) {
                this.tracks = tracks;
            }
        },
    };
}

function videoFixture(t, rvfc = true) {
    const env = environment();
    const uploads = [],
        events = [],
        callbacks = new Map();
    let frame = 0;
    const video = {
        videoWidth: 640,
        videoHeight: 360,
        readyState: 3,
        currentTime: 0,
        play: async () => {},
        pause() {},
        getVideoPlaybackQuality: () => ({ totalVideoFrames: frame }),
    };
    if (rvfc)
        Object.assign(video, {
            requestVideoFrameCallback(fn) {
                callbacks.set(++frame, fn);
                return frame;
            },
            cancelVideoFrameCallback(id) {
                callbacks.delete(id);
            },
        });
    globalThis.document = { createElement: () => video };
    globalThis.window = env;
    t.after(() => {
        delete globalThis.document;
        delete globalThis.window;
    });
    const state = new Map([
        ["active", 5],
        ["texture", "prior"],
        ["flip", true],
        ["premul", true],
        ["conversion", 7],
        ["unpack", "buffer"],
    ]);
    const before = new Map(state);
    const gl = {
        state,
        configured: 0,
        ACTIVE_TEXTURE: "active",
        TEXTURE_BINDING_2D: "texture",
        UNPACK_FLIP_Y_WEBGL: "flip",
        UNPACK_PREMULTIPLY_ALPHA_WEBGL: "premul",
        UNPACK_COLORSPACE_CONVERSION_WEBGL: "conversion",
        PIXEL_UNPACK_BUFFER_BINDING: "unpack",
        TEXTURE_2D: 3553,
        RGBA: 6408,
        UNSIGNED_BYTE: 5121,
        PIXEL_UNPACK_BUFFER: 35052,
        BROWSER_DEFAULT_WEBGL: 37444,
        getParameter: (key) => state.get(key),
        createTexture: () => ({}),
        deleteTexture() {},
        bindBuffer: (_, buffer) => state.set("unpack", buffer),
        activeTexture: (id) => state.set("active", id),
        bindTexture: (_, tex) => state.set("texture", tex),
        pixelStorei: (k, v) => state.set(k, v),
        texImage2D(...args) {
            assert.equal(state.get("unpack"), null);
            uploads.push(["image", ...args]);
        },
        texSubImage2D(...args) {
            uploads.push(["sub", ...args]);
        },
    };
    const app = new MeetWasmWebGL();
    app.create_js_message_bridge(1);
    app.transport.sessionGen = 3;
    Object.assign(app, {
        gl,
        memory: {},
        textures: [],
        webgl_limits: { max_texture_size: 8192 },
        to_wasm: {
            ToWasmMeetEvent: (b) => events.push(JSON.parse(new TextDecoder().decode(b))),
            ToWasmVideoPlaybackPrepared: (m) => events.push(m),
            ToWasmVideoTextureUpdated: (m) => events.push(m),
            ToWasmVideoPlaybackResourcesReleased: (m) => events.push(m),
        },
        ensure_video_animation_frame() {},
        do_wasm_pump() {
            this.pumped = true;
        },
    });
    function decode() {
        if (rvfc) {
            const [id, cb] = callbacks.entries().next().value;
            callbacks.delete(id);
            cb();
        } else frame++;
        app.update_video_textures();
        assert.deepEqual(state, before);
    }
    return { app, gl, video, events, uploads, decode, callbacks };
}

const args = { texture_id: 7, video_id_lo: 9, video_id_hi: 1, source_url: "rtc:amy-screen" };
test("RTC late attachment, decoded-frame deduplication, resize and session teardown", async (t) => {
    const { app, video, events, uploads, decode, callbacks, gl } = videoFixture(t);
    app.FromWasmPrepareVideoPlayback(args);
    assert.equal(callbacks.size, 0);
    const first = {};
    app.setRTCStream("amy-screen", first);
    assert.equal(video.srcObject, first);
    assert(video.muted && video.autoplay && video.playsInline);
    decode();
    app.update_video_textures();
    assert.equal(uploads.length, 1);
    assert.equal(uploads[0].at(-1), video);
    assert.equal(app.textures[7]._texture_target, gl.TEXTURE_2D);
    decode();
    video.videoWidth = 1280;
    decode();
    assert.deepEqual(
        uploads.map((a) => a[0]),
        ["image", "sub", "image"],
    );
    assert.equal(gl.configured, 2);
    assert.deepEqual(
        events.filter((e) => e.evt === "video_dimensions").map((e) => [e.session_gen, e.stream_key, e.width]),
        [
            [3, "amy-screen", 640],
            [3, "amy-screen", 1280],
        ],
    );
    assert.equal(events.filter((e) => e.current_position_lo === 0).length, 3);
    const stale = [...callbacks.values()][0];
    app.setRTCStream("amy-screen", {});
    stale();
    assert.equal(callbacks.size, 1);
    assert.notEqual(video.srcObject, first);
    app.FromWasmMeetCommand({ v: 1, cmd: "unlock_audio", session_gen: 4 });
    assert.equal(video.srcObject, null);
    assert.equal(callbacks.size, 0);
    assert.equal(app.rtcPlayers.size, 0);
    await Promise.resolve();
    assert(app.pumped);
});

test("RTC early attachment and frame counter fallback never fetch an RTC URL", (t) => {
    const { app, video, decode, uploads } = videoFixture(t, false);
    app.FromWasmPrepareVideoPlayback({ ...args, source_url: "https://example.org/video" });
    assert(app.delegated);
    app.setRTCStream("local", {});
    app.FromWasmPrepareVideoPlayback({ ...args, source_url: undefined, source: "rtc:local" });
    decode();
    app.update_video_textures();
    assert.equal(uploads.length, 1);
    app.setRTCStream("local", null);
    assert.equal(video.srcObject, null);
    assert.equal(app.textures[7], undefined);
    app.FromWasmEndVideoPlayback(args);
    assert.equal(app.rtcPlayers.size, 0);
});

test("failed texture upload restores all unpack and binding state", (t) => {
    const { app, gl, decode } = videoFixture(t);
    app.reject_texture_upload = () => {};
    gl.texImage2D = () => {
        throw Error("context loss");
    };
    app.setRTCStream("amy-screen", {});
    app.FromWasmPrepareVideoPlayback(args);
    decode();
    assert.equal(app.textures[7], undefined);
});

const tick = () => new Promise((resolve) => setImmediate(resolve));
test("activation commands enter browser APIs in the same task and stale permissions are discarded", async () => {
    const env = environment(),
        calls = [],
        events = [];
    let approve;
    const screen = {
        kind: "video",
        stop() {
            this.stopped = true;
        },
    };
    env.AudioContext = class {
        async resume() {
            calls.push("resume");
        }
        async close() {}
    };
    env.navigator.mediaDevices = {
        getDisplayMedia() {
            calls.push("picker");
            return new Promise((resolve) => (approve = resolve));
        },
        getUserMedia(options) {
            calls.push(Object.keys(options)[0]);
            return new Promise(() => {});
        },
    };
    env.navigator.clipboard = {
        writeText(text) {
            calls.push(text);
        },
    };
    const host = new MeetTransport(env, (e) => events.push(e));
    const cmd = (cmd, args = {}) => host.command({ v: 1, cmd, ...args });
    queueMicrotask(() => calls.push("tick"));
    cmd("start_screen_share");
    cmd("set_mic", { enabled: true });
    cmd("set_camera", { enabled: true });
    cmd("copy_text", { text: cn + "/j/" + code + "?pwd=secret" });
    assert.deepEqual(calls, ["picker", "resume", "audio", "resume", "video", origin + "/j/" + code]);
    cmd("leave_meeting");
    approve(stream(screen));
    await tick();
    assert(screen.stopped);
    assert(!events.some((e) => e.evt === "video_stream_ready"));
});

test("regions probe concurrently, reject unsafe endpoints, retry room 404 and pin WSS", async () => {
    const env = environment(),
        calls = [];
    let started = 0,
        release;
    const barrier = new Promise((resolve) => (release = resolve));
    env.fetch = async (url, options) => {
        assert.equal(options.redirect, "error");
        assert.equal(options.cache, "no-store");
        if (url === "/api/v1/regions")
            return response({
                canonical_base_url: origin + "/",
                edges: [
                    us,
                    cn + "/",
                    cn,
                    "http://mixed.invalid",
                    "https://user:pass@example.org",
                    "file:///x",
                ].map((api_base_url) => ({ api_base_url })),
            });
        if (url.endsWith("/healthz")) {
            if (++started === 2) release();
            await barrier;
            if (url.startsWith(us)) await new Promise((resolve) => setTimeout(resolve, 10));
            return response({});
        }
        calls.push(url);
        return url.startsWith(cn) ? response({}, 404) : response({ title: "OK" });
    };
    const api = new RegionalApi(env);
    const path = "/" + code + "/preview";
    await api.request(path, undefined, true);
    assert.equal(started, 2);
    assert.deepEqual(
        api.edges.map((e) => e.base),
        [cn, us],
    );
    assert.equal(api.active, us);
    await api.request(path, undefined, true);
    assert.deepEqual(
        calls,
        [cn, us, us].map((b) => b + "/api/v1/meetings" + path),
    );
    assert.equal(
        api.socket("wss://meeting.hagency.org/api/v1/ws?ticket=old", api.active).href,
        "wss://us-west.meeting.hagency.org/api/v1/ws",
    );
    assert.equal(api.invite(code), origin + "/j/" + code);
    assert.equal(env.location.origin, origin);
});

test("network failure falls back to origin but credential errors are final", async () => {
    const api = new RegionalApi(environment());
    await api.ready;
    api.active = us;
    let n = 0;
    api.env.fetch = async (url) => {
        n++;
        if (url.startsWith(us)) throw new TypeError("offline");
        return response({ state: "joined" });
    };
    assert.equal((await api.request("/" + code + "/join-guest", {}, true)).base, "");
    assert.equal(n, 2);
    api.active = us;
    api.env.fetch = async () => {
        n++;
        return response({ error: "wrong_pin" }, 403);
    };
    await assert.rejects(api.request("/" + code + "/join-guest", {}, true), { status: 403 });
    assert.equal(n, 3);
});

test("URL credentials and supplied tokens never authenticate guests; an anonymous creation grants one local join", async (t) => {
    const env = environment(),
        events = [],
        requests = [];
    env.fetch = async (url, options) => {
        if (url === "/api/v1/regions") return response({}, 404);
        requests.push([url, JSON.parse(options.body)]);
        if (url.endsWith("meetings"))
            return response({ meeting_code: code, pwd_token: "created-only", join_url: cn + "/j/" + code });
        return response({ state: "joined", session_ticket: "ticket", ws_url: "/api/v1/ws" });
    };
    const host = new MeetTransport(env, (e) => events.push(e));
    t.after(() => host.reset(true));
    assert.equal(env.location.href, origin + "/j/" + code + "?lang=zh");
    const join = {
        cmd: "join_meeting",
        meeting_code: code,
        display_name: "Test",
        pwd_token: "untrusted",
        passcode: "123456",
    };
    await host.execute(join);
    assert.deepEqual(requests.at(-1), [
        "/api/v1/meetings/" + code + "/join-guest",
        { display_name: "Test", passcode: "123456" },
    ]);
    const socket = env.sockets[0];
    socket.onopen();
    assert.deepEqual(socket.messages, [{ type: "auth", session_ticket: "ticket" }]);
    await host.execute({ cmd: "create_meeting", title: "Demo" });
    assert.equal(events.at(-1).meeting.join_url, origin + "/j/" + code);
    assert(!JSON.stringify(events).includes("created-only"));
    await host.execute(join);
    assert.deepEqual(requests.at(-1), [
        "/api/v1/meetings/" + code + "/join",
        { display_name: "Test", pwd_token: "created-only" },
    ]);
    await host.execute(join);
    assert(requests.at(-1)[0].endsWith("/join-guest"));
    env.stored.set("hm_s_" + code, JSON.stringify({ t: "resume", n: "Test" }));
    await host.execute(join);
    assert.deepEqual(requests.at(-1), [
        "/api/v1/meetings/" + code + "/guest-join",
        { display_name: "Test", resume_ticket: "resume" },
    ]);
});

const media =
    "m=video 9 UDP/TLS/RTP/SAVPF 96 97 98 99 100 101\r\na=mid:2\r\na=msid:random track\r\n" +
    "a=rtpmap:96 VP8/90000\r\na=fmtp:97 apt=96\r\na=rtpmap:98 H264/90000\r\n" +
    "a=fmtp:98 profile-level-id=42001f;packetization-mode=1\r\na=fmtp:99 apt=98\r\n" +
    "a=rtpmap:100 H264/90000\r\na=fmtp:100 packetization-mode=1;profile-level-id=42e01f\r\na=fmtp:101 apt=100\r\n";
test("SDP prioritizes constrained-baseline with its RTX, labels only owned m-lines", () => {
    const sdp = labelSdp(
        "v=0\r\nm=audio 9 RTP/AVP 0\r\na=mid:0\r\na=msid:r mic\r\n" + media,
        { audio: { mid: "0" }, screen: { mid: "2" } },
        "alice",
    );
    assert.match(sdp, /m=video 9 UDP\/TLS\/RTP\/SAVPF 100 101 98 99 96 97\r\n/);
    assert.match(sdp, /a=msid:alice mic/);
    assert.match(sdp, /a=content:slides\r\na=msid:alice-screen track/);
});

class FakePC {
    signalingState = "stable";
    added = [];
    operations = [];
    addTransceiver() {
        return { sender: { track: null } };
    }
    async setLocalDescription(desc) {
        this.operations.push(desc.type);
        this.localDescription = desc;
    }
    async setRemoteDescription(desc) {
        this.operations.push(desc.type);
        this.remoteDescription = desc;
    }
    async createAnswer() {
        return { type: "answer", sdp: "v=0\r\n" };
    }
    async addIceCandidate(c) {
        this.added.push(c.usernameFragment);
    }
    close() {
        this.closed = true;
    }
}

test("polite glare rollback and trickle ICE stay serialized across restart generations", async (t) => {
    const env = environment();
    env.RTCPeerConnection = FakePC;
    const sent = [];
    const session = new RtcSession(
        { env, self: "self", local: {}, quality: "auto", send: (s) => sent.push(s), toast: assert.fail },
        [],
    );
    t.after(() => session.close());
    session.pc.signalingState = "have-local-offer";
    const ice = (ufrag) => ({ type: "ice_candidate", candidate: "candidate:1 ufrag " + ufrag, sdp_mid: "2" });
    const offer = (ufrag) => ({ type: "sdp_offer", sdp: "v=0\r\na=ice-ufrag:" + ufrag + "\r\n" + media });
    await Promise.all([session.signal(ice("new")), session.signal(ice("old")), session.signal(offer("old"))]);
    assert.deepEqual(session.pc.operations, ["rollback", "offer", "answer"]);
    assert.deepEqual(session.pc.added, ["old"]);
    assert.equal(sent[0].type, "sdp_answer");
    await session.signal(offer("new"));
    await session.signal(ice("old"));
    assert.deepEqual(session.pc.added, ["old", "new"]);
});

test("a creator's participant passcode survives reload and ticket rotation in this tab only", async (t) => {
    const env = environment(), events = [];
    const key = "hm_s_" + code;
    env.RTCPeerConnection = FakePC;
    env.location.search = "?pwd=111111";
    env.localStorage = { getItem: () => null, setItem: assert.fail };
    env.fetch = async (url, options) => {
        if (url === "/api/v1/regions") return response({}, 404);
        if (url.endsWith("/meetings"))
            return response({
                meeting_code: code,
                passcode: "012345",
                host_passcode: "987654",
                pwd_token: "creator-only",
            });
        if (url.endsWith("/guest-join")) {
            assert.deepEqual(JSON.parse(options.body), { display_name: "A", resume_ticket: "first" });
            return response({ state: "joined", session_ticket: "second" });
        }
        return response({ state: "joined", session_ticket: "first" });
    };
    const host = new MeetTransport(env, () => {});
    t.after(() => host.reset(false));
    const welcome = () => env.sockets.at(-1).onmessage({
        data: JSON.stringify({ type: "welcome", self_peer_id: "alice" }),
    });
    const join = { cmd: "join_meeting", code, display_name: "A" };
    await host.execute({ cmd: "create_meeting", title: "Quick meeting" });
    await host.execute(join);
    assert.equal(env.stored.size, 0);
    welcome();
    assert.deepEqual(JSON.parse(env.stored.get(key)), { t: "first", n: "A", p: "012345" });
    host.reset(false);

    const reloaded = new MeetTransport(env, (event) => events.push(event));
    t.after(() => reloaded.reset(true));
    await reloaded.execute({ cmd: "boot" });
    assert.equal(events[0].saved_passcode, "012345");
    await reloaded.execute({ ...join, passcode: "222222" });
    welcome();
    assert.deepEqual(JSON.parse(env.stored.get(key)), { t: "second", n: "A", p: "012345" });
    reloaded.execute({ cmd: "leave_meeting" });
    assert.equal(env.stored.size, 0);
});

test("waiting admission uses the new ticket, persists only after welcome, and clears on explicit leave", async (t) => {
    const env = environment(),
        events = [];
    env.RTCPeerConnection = FakePC;
    const host = new MeetTransport(env, (e) => events.push(e));
    t.after(() => host.reset(true));
    host.api.request = async () => ({ data: { state: "waiting", wait_ticket: "wait" }, base: "" });
    const join = { cmd: "join_meeting", code, display_name: "A", passcode: "003456" };
    await host.execute(join);
    env.sockets[0].onopen();
    assert.equal(env.stored.size, 0);
    const receive = (msg) => env.sockets.at(-1).onmessage({ data: JSON.stringify(msg) });
    receive({ type: "waiting_room_decision", admitted: true, session_ticket: "approved" });
    env.sockets[1].onopen();
    assert.equal(env.sockets[1].messages[0].session_ticket, "approved");
    assert.equal(env.stored.size, 0);
    receive({ type: "welcome", self_peer_id: "alice", participants: [] });
    assert.deepEqual(JSON.parse(env.stored.get("hm_s_" + code)), { t: "approved", n: "A", p: "003456" });
    host.execute({ cmd: "leave_meeting" });
    assert.equal(env.stored.size, 0);
    assert(!JSON.stringify(events).includes("approved"));
    // A failed admission and a malformed PIN cannot repopulate the forgotten password.
    await host.execute(join);
    receive({ type: "waiting_room_decision", admitted: false });
    await host.execute({ ...join, passcode: "１２３４５６" });
    receive({ type: "waiting_room_decision", admitted: true, session_ticket: "new" });
    receive({ type: "welcome", self_peer_id: "alice" });
    assert.deepEqual(JSON.parse(env.stored.get("hm_s_" + code)), { t: "new", n: "A" });
});

test("screen ABR requires fresh matching reports and scales both axes", () => {
    const cap = { id: "screen", getSettings: () => ({ width: 5120, height: 1440 }) };
    const ab = new ScreenAdaptation();
    for (const [tier, rate, fps, scale] of [
        ["ultra", 12000000, 60, 2],
        ["fhd", 6000000, 60, 8 / 3],
        ["hd", 2200000, 30, 4],
    ]) {
        assert.deepEqual(screenEncoding(cap, tier), {
            maxFramerate: fps,
            maxBitrate: rate,
            scaleResolutionDownBy: scale,
        });
    }
    const stats = (n, stamp) =>
        new Map([
            [
                "s",
                {
                    id: "s",
                    type: "outbound-rtp",
                    ssrc: 1,
                    trackIdentifier: "screen",
                    timestamp: n * 1000,
                    packetsSent: n * 100,
                },
            ],
            ["r", { id: "r", type: "remote-inbound-rtp", ssrc: 1, timestamp: stamp, packetsLost: 0 }],
        ]);
    const loss = (stamp) =>
        networkQuality(stats(2, stamp), stats(1, 1000), { sender: { track: cap } }, { screen: cap })
            .screenLoss;
    let tier = "ultra";
    for (let i = 0; i < 2; i++) tier = ab.next(tier, 210, 0, undefined);
    assert.equal(tier, "hd");
    for (let i = 0; i < 7; i++) tier = ab.next(tier, 20, 0, loss(1000));
    assert.equal(tier, "hd");
    for (let i = 0; i < 6; i++) tier = ab.next(tier, 20, 0, loss(2000));
    assert.equal(tier, "ultra");
});

test("switching presets back to auto, deferred encoder parameters and same-track resize", async (t) => {
    const env = environment();
    env.RTCPeerConnection = FakePC;
    const host = new MeetTransport(env, assert.fail);
    const track = { kind: "video", stop() {}, getSettings: () => ({ width, height: 720 }) };
    let width = 1280,
        negotiated = false;
    const encoded = [];
    host.local.screen = track;
    const rtc = (host.rtc = new RtcSession(host, []));
    t.after(() => rtc.close());
    rtc.slots.screen.sender = {
        track,
        getParameters: () => ({ encodings: negotiated ? [{}] : [] }),
        async setParameters(p) {
            encoded.push(p.encodings[0]);
        },
    };
    rtc.pc.getStats = async () => new Map();
    host.onEvent = (e) => assert.equal(e.evt, "network_quality");
    host.execute({ cmd: "set_share_quality", mode: "hd" });
    await rtc.chain;
    assert.equal(rtc.applied, undefined);
    negotiated = true;
    await rtc.sample();
    await rtc.chain;
    assert.equal(encoded.at(-1).maxBitrate, 2_200_000);
    host.execute({ cmd: "set_share_quality", mode: "ultra" });
    host.execute({ cmd: "set_share_quality", mode: "auto" });
    await rtc.chain;
    assert.equal(host.quality, "auto");
    host.execute({ cmd: "set_share_quality", mode: "ultra" });
    await rtc.chain;
    assert.equal(encoded.at(-1).scaleResolutionDownBy, 1);
    width = 5120;
    await rtc.sample();
    await rtc.chain;
    assert.deepEqual(encoded.at(-1), { maxBitrate: 12_000_000, maxFramerate: 60, scaleResolutionDownBy: 2 });
    assert.throws(() => host.execute({ cmd: "set_share_quality", mode: "constructor" }), /invalid_quality/);
});

test("native stop sharing releases the track and publishes the muted state", async () => {
    const env = environment(),
        streams = [],
        events = [];
    const track = {
        kind: "video",
        stop() {
            this.stopped = true;
        },
    };
    env.navigator.mediaDevices.getDisplayMedia = async () => stream(track);
    const host = new MeetTransport(
        env,
        (e) => events.push(e),
        (key, s) => streams.push([key, s]),
    );
    await host.execute({ cmd: "start_screen_share" });
    assert.equal(events.at(-1).screen_sharing, true);
    track.onended();
    assert(track.stopped);
    assert.deepEqual(streams.at(-1), ["local-screen", null]);
    assert.equal(events.at(-2).evt, "video_stream_removed");
    assert.equal(events.at(-1).screen_sharing, false);
});

test("private speech fails closed and never forwards a late recognition result", async () => {
    const env = environment(),
        privateResults = [];
    env.HAGENCY_PERSONAL_AGENTS = ["A", "B"];
    env.CustomEvent = class {
        constructor(type, { detail }) {
            this.type = type;
            this.detail = detail;
        }
    };
    env.dispatchEvent = (e) => privateResults.push(e.detail);
    const host = new MeetTransport(env, () => {});
    const mic = {
        enabled: true,
        stop() {
            this.enabled = false;
        },
    };
    host.local.audio = mic;
    const cmd = { cmd: "set_local_whisper", enabled: true, agents: ["B", "not-configured"] };
    assert.throws(() => host.execute(cmd), /whisper_unavailable/);
    assert(!mic.enabled);
    env.SpeechRecognition = class {
        start() {}
        abort() {
            this.aborted = true;
        }
    };
    host.execute(cmd);
    const recognition = host.recognition;
    await assert.rejects(host.execute({ cmd: "set_mic", enabled: true }), /private_whisper_active/);
    const result = { resultIndex: 0, results: [[{ transcript: "私密 📎" }]] };
    recognition.onresult(result);
    host.execute({ ...cmd, enabled: false });
    recognition.onresult(result);
    assert(recognition.aborted);
    assert.deepEqual(privateResults, [{ text: "私密 📎", agents: ["B"] }]);
    assert(!host.local.audio);
});

test("boot strips URL tokens before routing, and legacy clipboard stays synchronous", async () => {
    const env = environment(),
        events = [];
    const area = {
        style: {},
        select() {
            this.selected = true;
        },
        remove() {
            this.removed = true;
        },
    };
    env.document = {
        createElement: () => area,
        body: { append() {} },
        execCommand(cmd) {
            assert.equal(cmd, "copy");
            assert(area.selected);
            return true;
        },
    };
    const host = new MeetTransport(env, (e) => events.push(e));
    await host.execute({ cmd: "boot" });
    assert.equal(events[0].meeting_code, code);
    assert.equal(events[0].evt, "init");
    assert.equal(events[0].saved_passcode, "");
    assert(events.some((e) => e.evt === "regions_resolved"));
    host.execute({ cmd: "set_route", code });
    assert.equal(env.location.href, origin + "/j/" + code);
    host.execute({ cmd: "copy_text", text: cn + "/j/" + code + "?pwd=secret" });
    assert(area.removed);
    assert.equal(area.value, origin + "/j/" + code);
});

test("remote suffixes resolve to the longest peer ID and late track endings cannot remove replacements", (t) => {
    const env = environment(),
        events = [];
    env.RTCPeerConnection = FakePC;
    const host = new MeetTransport(env, (e) => events.push(e));
    t.after(() => host.reset(true));
    host.peers.add("participant");
    host.peers.add("participant-42");
    const rtc = (host.rtc = new RtcSession(host, []));
    const deliver = (track) =>
        rtc.pc.ontrack({ track, streams: [{ id: "participant-42-screen-2" }], transceiver: { mid: "4" } });
    const first = { kind: "video" },
        second = { kind: "video" };
    deliver(first);
    const stale = first.onended;
    deliver(second);
    stale();
    assert.equal(host.remote.get("participant-42-screen").track, second);
    assert.equal(events.at(-1).peer_id, "participant-42");
    assert.equal(events.at(-1).is_screen_share, true);
    second.onended();
    assert.equal(events.at(-1).evt, "video_stream_removed");
});

test("custom Wasm loader formats room deep links, tracks monotonic progress, and crossfades cleanly", () => {
    const classes = new Set();
    const nodes = {
        ".meet_loader_title": { textContent: "" },
        ".meet_loader_room": { textContent: "", hidden: true },
        ".meet_loader_stage": { textContent: "" },
        ".meet_loader_pct": { textContent: "" },
        ".meet_loader_bar": {
            vars: {},
            style: {
                setProperty(k, v) {
                    nodes[".meet_loader_bar"].vars[k] = v;
                },
            },
        },
        ".meet_loader_error": { textContent: "", hidden: true },
        ".meet_loader_retry": { textContent: "", hidden: true, onclick: null },
    };
    const root = {
        classList: { add: (c) => classes.add(c) },
        querySelector: (sel) => nodes[sel] || null,
    };
    const doc = { querySelector: (sel) => (sel === ".canvas_loader" ? root : null) };
    const win = {
        navigator: { language: "zh-CN" },
        location: { pathname: "/j/844128025", search: "" },
    };
    const loader = createMeetLoader(doc, win);
    assert.equal(nodes[".meet_loader_title"].textContent, "正在进入会议空间");
    assert.equal(nodes[".meet_loader_room"].textContent, "会议号 844-128-025");
    assert.equal(nodes[".meet_loader_room"].hidden, false);
    assert.equal(nodes[".meet_loader_pct"].textContent, "6%");

    loader.setProgress(0.64, "正在加载…");
    assert.equal(nodes[".meet_loader_pct"].textContent, "64%");
    // Monotonic guard: a lower ratio never moves the bar backward.
    loader.setProgress(0.4, "回退测试");
    assert.equal(nodes[".meet_loader_pct"].textContent, "64%");

    loader.complete();
    assert.equal(nodes[".meet_loader_pct"].textContent, "100%");
    assert(classes.has("is-ready"));
});

test("default Makepad captions never replace the mobile meeting title", (t) => {
    const doc = globalThis.document;
    t.after(() => {
        if (doc) globalThis.document = doc;
        else delete globalThis.document;
    });
    globalThis.document = {};
    const host = new MeetWasmWebGL();
    for (const title of ["Makepad", "  Makepad ", "", null]) {
        host.FromWasmSetDocumentTitle({ title });
        assert.equal(document.title, "HAgency Meet");
    }
    host.FromWasmSetDocumentTitle({ title: " 设计评审 " });
    assert.equal(document.title, "设计评审");
});

function mobileHost(t) {
    const doc = new EventTarget();
    const canvas = new EventTarget();
    doc.documentElement = {};
    canvas.ownerDocument = doc;
    const orientation = {};
    for (const [key, value] of Object.entries({ document: doc, screen: { orientation } })) {
        const original = Object.getOwnPropertyDescriptor(globalThis, key);
        Object.defineProperty(globalThis, key, { configurable: true, value });
        t.after(() => {
            if (original) Object.defineProperty(globalThis, key, original);
            else delete globalThis[key];
        });
    }
    const host = new MeetWasmWebGL({}, {}, canvas);
    const events = [];
    host.transport = {
        sessionGen: 3,
        emit: (evt, fields) => events.push({ evt, ...fields }),
        command: assert.fail,
        toast: assert.fail,
    };
    const toggle = (enabled, session_gen = 3) =>
        host.FromWasmMeetCommand({ v: 1, cmd: "set_landscape_fullscreen", session_gen, enabled });
    return { doc, canvas, orientation, toggle, events };
}

test("mobile viewport cancels native pinch but still delivers canvas touches to Makepad", (t) => {
    const { doc, canvas } = mobileHost(t);
    for (const type of ["gesturestart", "gesturechange", "gestureend"]) {
        const event = new Event(type, { cancelable: true });
        doc.dispatchEvent(event);
        assert(event.defaultPrevented);
    }
    const received = [];
    canvas.addEventListener("touchmove", (e) => received.push(e.touches.length));
    for (const count of [1, 2, 3]) {
        const event = new Event("touchmove", { cancelable: true });
        event.touches = Array(count);
        canvas.dispatchEvent(event);
        assert.equal(event.defaultPrevented, count > 1);
    }
    assert.deepEqual(received, [1, 2, 3]);
});

test("landscape fullscreen uses the current gesture and reports native Back or Escape once", (t) => {
    const { doc, orientation, toggle, events } = mobileHost(t);
    const calls = [];
    doc.documentElement.requestFullscreen = function () {
        assert.equal(this, doc.documentElement);
        calls.push("request");
    };
    doc.documentElement.webkitRequestFullscreen = assert.fail;
    doc.exitFullscreen = () => calls.push("exit");
    orientation.lock = (mode) => calls.push(mode);
    orientation.unlock = () => calls.push("unlock");
    toggle(true, 2);
    assert.deepEqual(calls, []);
    toggle(true);
    assert.deepEqual(calls, ["request", "landscape"]);
    doc.fullscreenElement = doc.documentElement;
    doc.dispatchEvent(new Event("fullscreenchange"));
    toggle(true);
    assert.deepEqual(calls, ["request", "landscape", "landscape"]);
    assert.deepEqual(events, []);
    doc.fullscreenElement = null;
    doc.dispatchEvent(new Event("fullscreenchange"));
    doc.dispatchEvent(new Event("webkitfullscreenchange"));
    assert.deepEqual(events, [{ evt: "fullscreen_changed", active: false }]);
    toggle(false);
    assert.equal(calls.at(-1), "unlock");
    doc.fullscreenElement = doc.documentElement;
    doc.dispatchEvent(new Event("fullscreenchange"));
    toggle(false);
    assert.deepEqual(calls.slice(-2), ["unlock", "exit"]);
});

test("WebKit-prefixed fullscreen and orientation unlock work without the standard API", (t) => {
    const { doc, orientation, toggle, events } = mobileHost(t);
    const calls = [];
    doc.documentElement.webkitRequestFullscreen = () => {
        calls.push("enter");
        doc.webkitFullscreenElement = doc.documentElement;
        doc.dispatchEvent(new Event("webkitfullscreenchange"));
    };
    doc.webkitExitFullscreen = () => {
        calls.push("exit");
        doc.webkitFullscreenElement = null;
        doc.dispatchEvent(new Event("webkitfullscreenchange"));
    };
    orientation.unlock = () => calls.push("unlock");
    toggle(true);
    toggle(false);
    assert.deepEqual(calls, ["enter", "unlock", "exit"]);
    assert.deepEqual(events, [{ evt: "fullscreen_changed", active: false }]);
});

test("unsupported, throwing and rejected display APIs leave Wasm landscape fallback alone", async (t) => {
    const { doc, orientation, toggle, events } = mobileHost(t);
    toggle(true);
    toggle(false);
    for (const deny of [
        () => { throw new Error("unsupported"); },
        () => Promise.reject(new Error("denied")),
    ]) {
        doc.documentElement.requestFullscreen = orientation.lock = deny;
        doc.exitFullscreen = orientation.unlock = deny;
        toggle(true);
        doc.fullscreenElement = doc.documentElement;
        toggle(false);
        doc.fullscreenElement = null;
    }
    await tick();
    assert.deepEqual(events, []);
});

test("unnamed devices use the saved language or WebView locale without changing hardware names", async () => {
    const env = environment();
    const events = [];
    env.navigator.language = "en-US";
    env.localStorage = { getItem: () => "zh-CN" };
    env.navigator.mediaDevices.enumerateDevices = async () => [
        { kind: "audioinput", label: "" },
        { kind: "audioinput", label: "AirPods" },
        { kind: "audiooutput" },
        { kind: "videoinput", label: " " },
    ];
    const host = new MeetTransport(env, (e) => events.push(e));
    await host.listDevices();
    assert.deepEqual(events.at(-1).devices, {
        audio: ["麦克风 1", "AirPods"], video: ["摄像头 1"], speaker: ["扬声器 1"],
    });
    env.localStorage.getItem = () => { throw new Error("Storage denied"); };
    await host.listDevices();
    assert.deepEqual(events.at(-1).microphones, ["Microphone 1", "AirPods"]);
});

test("parallel Wasm and CJK preload reuses bytes and holds the loader through two redraw frames", async (t) => {
    const frames = [], calls = [], delivered = [], steps = [];
    const original = globalThis.requestAnimationFrame;
    t.after(() => {
        if (original) globalThis.requestAnimationFrame = original;
        else delete globalThis.requestAnimationFrame;
    });
    globalThis.requestAnimationFrame = (callback) => frames.push(callback);
    class Host extends MeetWasmWebGL {
        static async instantiate_wasm() { return {}; }
        do_wasm_pump() { steps.push("pump"); }
        string_to_u8(text) {
            assert.match(text, /content-type: font\/ttf\r\n/);
            return { ptr: 12, len: text.length };
        }
        array_to_u8(bytes) {
            assert.deepEqual([...bytes], [9, 8, 7, 6]);
            return { ptr: 64, len: bytes.length };
        }
    }
    const font = "/wasm/makepad_widgets/resources/LXGWWenKaiRegular.ttf";
    const wasm = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]);
    let releaseFont;
    const env = {
        fetch(url) {
            calls.push(url);
            if (url === "main.wasm") return Promise.resolve(new Response(wasm));
            return new Promise((resolve) => (releaseFont = resolve));
        },
    };
    const boot = Host.boot({
        wasmUrl: "main.wasm", wasmBytes: wasm.length, preloadFonts: [{ url: font + "?v=2", bytes: 4 }], env,
    });
    assert.deepEqual(calls.sort(), [font + "?v=2", "main.wasm"]);
    const { webgl: host, loader } = await boot;
    t.after(() => clearTimeout(host._meetLoaderTimer));
    host.exports = { wasm_network_http_response: (...args) => delivered.push(args) };
    host.to_wasm = { ToWasmRedrawAll: () => steps.push("redraw") };
    assert(Math.abs(loader.progress - (0.06 + 0.88 * 8 / 12)) < 1e-6);
    host.remove_canvas_loader();
    assert.equal(frames.length, 0);
    const entry = {
        method: "GET", fetch_url: origin + font + "#resource", max_body: 4,
        request_id_lo: 1, request_id_hi: 2, metadata_id_lo: 3, metadata_id_hi: 4,
    };
    const pending = host.network_http_dispatch(entry);
    assert.equal(host.preloadedFonts.size, 0);
    assert.equal(host._pendingFontCount, 1);
    host.remove_canvas_loader();
    assert.equal(frames.length, 0);
    releaseFont(new Response(new Uint8Array([9, 8, 7, 6]), { headers: { "Content-Type": "font/ttf" } }));
    await pending;
    assert.equal(entry.state, "done");
    assert.equal(host._pendingFontCount, 0);
    assert.equal(host.networkRequest, undefined);
    assert.equal(calls.length, 2);
    assert.deepEqual(delivered, [[1, 2, 3, 4, 200, 12, "content-type: font/ttf\r\n".length, 64, 4]]);
    assert.deepEqual(steps, ["pump", "redraw", "pump"]);
    frames.shift()();
    assert.deepEqual(steps.slice(-2), ["redraw", "pump"]);
    assert.equal(loader.progress, 0.94);
    frames.shift()();
    assert.equal(loader.progress, 1);
});

test("font size limits, fallback HTTP, no-preload and expired loader deadline", async () => {
    const host = new MeetWasmWebGL();
    const path = "/wasm/latin.otf";
    const errors = [];
    host.preloadedFonts = new Map([[path, Promise.resolve({ status: 200, bytes: new Uint8Array(4) })]]);
    host.exports = { wasm_network_http_error: (...args) => errors.push(args) };
    host.do_wasm_pump = () => {};
    host.string_to_u8 = () => ({ ptr: 5, len: 6 });
    const request = { method: "GET", fetch_url: path, max_body: 3 };
    await host.network_http_dispatch(request);
    assert.equal(errors.length, 1);
    assert.equal(host._pendingFontCount, 0);
    const next = { ...request, fetch_url: "/wasm/other.ttf" };
    host.network_http_dispatch(next);
    assert.equal(host.networkRequest, next);
    assert.equal(host._pendingFontCount, 1);
    host.network_http_finish(next);
    assert.equal(host._pendingFontCount, 0);
    host.meetLoader = createMeetLoader();
    host.remove_canvas_loader();
    assert.equal(host.meetLoader.progress, 1);
    const expired = new MeetWasmWebGL();
    expired.meetLoader = createMeetLoader();
    expired.preloadedFonts = new Map([["/LXGWWenKaiBold.ttf", Promise.resolve(null)]]);
    expired.fontDeadline = 0;
    expired.remove_canvas_loader();
    assert.equal(expired.meetLoader.progress, 1);
});

test("display audio uses unprocessed capture, toggles live and stays independent of the mic", async (t) => {
    const env = environment(),
        events = [],
        replaced = [],
        calls = [];
    const mic = mediaTrack("audio"),
        video = mediaTrack("video"),
        sound = mediaTrack("audio");
    env.navigator.mediaDevices.getDisplayMedia = async (options) => {
        calls.push(options);
        return stream(video, sound);
    };
    const host = new MeetTransport(env, (event) => events.push(event));
    t.after(() => host.reset(true));
    host.rtc = { replace: (kind) => replaced.push(kind), close() {} };
    host.replace("audio", mic);
    const pending = host.execute({ cmd: "start_screen_share" });
    assert.deepEqual(calls[0].audio, {
        echoCancellation: false,
        noiseSuppression: false,
        autoGainControl: false,
        suppressLocalAudioPlayback: false,
    });
    assert.equal(calls[0].systemAudio, "include");
    await pending;
    assert.equal(host.local.screen_audio, sound);
    assert.equal(events.at(-1).screen_audio, true);
    assert.deepEqual(replaced, ["audio", "screen", "screen_audio"]);
    assert.deepEqual(
        events.filter((e) => e.evt === "video_stream_ready").map((e) => e.stream_key),
        ["local-screen"],
    );
    for (const enabled of [false, true]) {
        host.execute({ cmd: "set_share_audio", enabled });
        assert.equal(sound.enabled, enabled);
        assert.equal(events.at(-1).evt, "local_media_changed");
        assert.equal(events.at(-1).screen_audio, enabled);
        assert.equal(mic.readyState, "live");
    }
    await host.execute({ cmd: "set_mic", enabled: false });
    assert.equal(mic.readyState, "ended");
    assert.equal(sound.readyState, "live");
    assert.equal(events.at(-1).screen_audio, true);
    await host.execute({ cmd: "stop_screen_share" });
    assert.equal(video.readyState, "ended");
    assert.equal(sound.readyState, "ended");
    assert.equal(host.local.screen_audio, null);
    assert.equal(events.at(-1).screen_audio, false);
    assert.deepEqual(replaced.slice(-2), ["screen", "screen_audio"]);
});

test("fallback constraints preserve audio preference and the picker may return only video", async (t) => {
    const env = environment(),
        calls = [],
        events = [];
    const host = new MeetTransport(env, (e) => events.push(e));
    t.after(() => host.reset(true));
    const video = mediaTrack("video"),
        extra = mediaTrack("audio");
    env.navigator.mediaDevices.getDisplayMedia = async (options) => {
        calls.push(options);
        if (calls.length === 1) throw new TypeError("unsupported");
        return stream(video);
    };
    await host.execute({ cmd: "start_screen_share" });
    assert.deepEqual(calls[1], { video: true, audio: true });
    assert.equal(host.local.screen, video);
    assert.equal(events.at(-1).screen_audio, false);
    host.execute({ cmd: "set_share_audio", enabled: false });
    host.reset(true);
    env.navigator.mediaDevices.getDisplayMedia = async (options) => {
        calls.push(options);
        return stream(mediaTrack("video"), extra);
    };
    await host.execute({ cmd: "start_screen_share" });
    assert.equal(calls.at(-1).audio, false);
    assert.equal(calls.at(-1).systemAudio, "exclude");
    assert.equal(extra.readyState, "ended");
    assert.equal(host.local.screen_audio, null);
    await host.execute({ cmd: "start_screen_share", share_audio: true });
    assert.equal(calls.at(-1).systemAudio, "include");
    assert.equal(host.local.screen_audio, null);
});

test("audio ending alone, replacing a display and the native Stop button release the right tracks", async (t) => {
    const env = environment(),
        events = [],
        replaced = [];
    const host = new MeetTransport(env, (e) => events.push(e));
    t.after(() => host.reset(true));
    host.rtc = { replace: (k) => replaced.push(k), close() {} };
    const start = async () => {
        const video = mediaTrack("video"),
            audio = mediaTrack("audio");
        env.navigator.mediaDevices.getDisplayMedia = async () => stream(video, audio);
        await host.execute({ cmd: "start_screen_share" });
        return { video, audio };
    };
    const first = await start();
    first.audio.onended();
    assert.equal(host.local.screen, first.video);
    assert.equal(host.local.screen_audio, null);
    assert.equal(replaced.at(-1), "screen_audio");
    assert.equal(events.at(-1).screen_audio, false);
    const second = await start();
    const stale = second.audio.onended;
    const third = await start();
    stale();
    assert.equal(second.audio.readyState, "ended");
    assert.equal(host.local.screen_audio, third.audio);
    third.video.onended();
    assert.equal(third.audio.readyState, "ended");
    assert.equal(host.local.screen_audio, null);
    assert.equal(host.local.screen, null);
    const fourth = await start();
    host.execute({ cmd: "leave_meeting" });
    assert.equal(fourth.video.readyState, "ended");
    assert.equal(fourth.audio.readyState, "ended");
});

test("pending screen permissions cannot override newer mute or leave commands", async () => {
    const env = environment(),
        host = new MeetTransport(env, () => {});
    let allow;
    env.navigator.mediaDevices.getDisplayMedia = () => new Promise((resolve) => (allow = resolve));
    const sound = mediaTrack("audio");
    const pending = host.execute({ cmd: "start_screen_share" });
    host.execute({ cmd: "set_share_audio", enabled: false });
    allow(stream(mediaTrack("video"), sound));
    await pending;
    assert.equal(sound.enabled, false);
    const stale = host.execute({ cmd: "start_screen_share", share_audio: true });
    host.execute({ cmd: "leave_meeting" });
    const video = mediaTrack("video"),
        audio = mediaTrack("audio");
    allow(stream(video, audio));
    await stale;
    for (const track of [audio, video, sound]) assert.equal(track.readyState, "ended");
    assert.equal(host.local.screen_audio, null);
});

test("dedicated sendonly presentation audio and video share a stream and screen MSID", (t) => {
    const env = environment(),
        slots = [];
    env.RTCPeerConnection = class extends FakePC {
        addTransceiver(kind, options) {
            slots.push({ kind, ...options });
            return { mid: String(slots.length - 1), sender: { track: null } };
        }
    };
    const host = new MeetTransport(env, () => {});
    const rtc = new RtcSession(host, []);
    t.after(() => rtc.close());
    assert.deepEqual(
        slots.map((s) => s.kind),
        ["audio", "video", "video", "audio"],
    );
    assert(slots.every((s) => s.direction === "sendonly"));
    assert.equal(slots[2].streams[0], slots[3].streams[0]);
    assert.notEqual(slots[0].streams[0], slots[3].streams[0]);
    const original =
        "v=0\r\n" +
        slots
            .map(
                ({ kind }, i) =>
                    "m=" +
                    kind +
                    " 9 RTP/AVP 0\r\na=mid:" +
                    i +
                    "\r\na=msid:old track" +
                    i +
                    "\r\na=ssrc:123 msid:old track" +
                    i +
                    "\r\n",
            )
            .join("");
    const sections = labelSdp(original, rtc.slots, "alice").split("\nm=").slice(1);
    for (const [i, section] of sections.entries()) {
        const name = i < 2 ? "alice" : "alice-screen";
        assert(section.includes("a=msid:" + name + " track" + i));
        assert(section.includes("a=ssrc:123 msid:" + name + " track" + i));
        assert.equal(section.includes("a=content:slides"), i === 2);
    }
});

test("remote mic and screen sound have independent playback, speaker routing and mic-only metering", async (t) => {
    const env = environment(),
        events = [];
    env.document = {
        createElement(tag) {
            assert.equal(tag, "audio");
            return {
                plays: 0,
                async play() {
                    this.plays++;
                },
                pause() {
                    this.paused = true;
                },
                async setSinkId(id) {
                    this.sink = id;
                },
            };
        },
    };
    env.AudioContext = class {
        async resume() {}
        async close() {}
        createAnalyser() {
            return {
                getFloatTimeDomainData(samples) {
                    samples.fill(0.05);
                },
            };
        }
        createMediaStreamSource() {
            return { connect() {}, disconnect() {} };
        }
    };
    const host = new MeetTransport(env, (e) => events.push(e));
    t.after(() => host.reset(true));
    host.selected.speaker = "initial";
    const mic = mediaTrack("audio"),
        sound = mediaTrack("audio");
    host.receive(mic, "alice", false);
    host.receive(sound, "alice", true);
    const a = host.remote.get("audio:alice").audio,
        b = host.remote.get("audio:alice-screen").audio;
    assert.notEqual(a, b);
    assert.equal(a.srcObject.tracks[0], mic);
    assert.equal(b.srcObject.tracks[0], sound);
    assert.deepEqual([a.sink, b.sink], ["initial", "initial"]);
    host.execute({ cmd: "unlock_audio" });
    assert.deepEqual([a.plays, b.plays], [2, 2]);
    assert.deepEqual([...host.meters.keys()], ["audio:alice"]);
    host.devices.speaker = [{ deviceId: "new" }];
    await host.execute({ cmd: "pick_device", kind: "speaker", index: 0 });
    assert.deepEqual([a.sink, b.sink], ["new", "new"]);
    await new Promise((resolve) => setTimeout(resolve, 145));
    assert.deepEqual(Object.keys(events.find((e) => e.evt === "speaking_levels").levels), ["alice"]);
    sound.onended();
    assert(b.paused);
    assert.equal(b.srcObject, null);
    assert.equal(host.remote.get("audio:alice").audio, a);
    assert(!a.paused);
    host.dropPeer("alice");
    assert(a.paused);
    assert.equal(host.meters.size, 0);
});

test("moderation separates public mic mute from guest screen revocation", async (t) => {
    const env = environment();
    const host = new MeetTransport(env, () => {});
    t.after(() => host.reset(true));
    host.connect({ state: "joined", session_ticket: "test" }, "");
    host.self = "alice";
    host.role = "guest";
    const signal = (message) => env.sockets[0].onmessage({ data: JSON.stringify(message) });
    const control = (command) => signal({ type: "host_control_applied", by_peer_id: "host", command });
    for (const action of ["mute_peer", "mute_all"]) {
        const mic = mediaTrack("audio"),
            sound = mediaTrack("audio"),
            video = mediaTrack("video");
        host.replace("audio", mic);
        host.replace("screen", video, sound);
        control({ action, peer_id: "alice" });
        assert.equal(mic.readyState, "ended");
        assert.equal(sound.readyState, "live");
        if (action === "mute_peer") control({ action: "set_guest_screen_share", allowed: false });
        else signal({ type: "peer_media_updated", peer_id: "alice", screen_sharing: false });
        assert.equal(sound.readyState, "ended");
        assert.equal(video.readyState, "ended");
    }
});

test("simulated screen capture releases its Web Audio context and tone on stop", async (t) => {
    const env = environment(),
        audio = mediaTrack("audio"),
        video = mediaTrack("video");
    env.location.search = "?simscreen=1&simscreenaudio=1";
    env.document = {
        createElement: () => ({
            getContext: () => ({ fillRect() {}, fillText() {} }),
            captureStream: () => stream(video),
        }),
    };
    const calls = [];
    env.AudioContext = class {
        createMediaStreamDestination() {
            return { stream: stream(audio) };
        }
        createGain() {
            return { gain: {}, connect() {}, disconnect() {} };
        }
        createOscillator() {
            return {
                connect() {},
                disconnect() {},
                start() {
                    calls.push("start");
                },
                stop() {
                    calls.push("stop");
                },
            };
        }
        async resume() {}
        async close() {
            calls.push("close");
        }
    };
    const host = new MeetTransport(env, () => {});
    t.after(() => host.reset(true));
    await host.execute({ cmd: "start_screen_share" });
    assert.equal(host.local.screen_audio, audio);
    await host.execute({ cmd: "stop_screen_share" });
    assert.deepEqual(calls, ["start", "stop", "close"]);
    assert.equal(audio.readyState, "ended");
    assert.equal(video.readyState, "ended");
});
