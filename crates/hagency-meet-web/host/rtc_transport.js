// Hagency v1 signaling and browser media. No UI or media bytes cross the JSON bridge.
const digits = (value) => String(value ?? "").replace(/[- ]/g, "");
function validCode(value) {
    const code = digits(value);
    if (!/^[1-9]\d{8}$/.test(code)) throw Error("invalid_code");
    return code;
}

export function stripInvitePassword(env) {
    const url = new URL(env.location.href);
    const hash = new URLSearchParams(url.hash.replace(/^#\??/, ""));
    if (url.searchParams.has("pwd") || hash.has("pwd")) {
        url.searchParams.delete("pwd");
        if (hash.has("pwd")) {
            hash.delete("pwd");
            url.hash = hash.toString();
        }
        env.history.replaceState(null, "", url);
    }
    return url;
}

function baseUrl(raw, secure, publicOnly = false) {
    try {
        const url = new URL(raw);
        if (url.protocol !== "https:" && (secure || url.protocol !== "http:")) return "";
        if (url.username || url.password || url.search || url.hash) return "";
        if (publicOnly && (/^[\d.]+$/.test(url.hostname) || url.hostname.startsWith("["))) return "";
        return url.href.replace(/\/+$/, "");
    } catch {
        return "";
    }
}

export class RegionalApi {
    constructor(env) {
        this.env = env;
        this.secure = env.location.protocol === "https:";
        this.canonical = baseUrl(env.location.origin, this.secure, true) || "https://meeting.hagency.org";
        this.active = "";
        this.edges = [];
        this.serial = 0;
        this.ready = this.discover().catch(() => {});
    }

    async fetch(url, timeout, body, probe = false) {
        const controller = new AbortController();
        const timer = setTimeout(() => controller.abort(), timeout);
        try {
            const response = await this.env.fetch(url, {
                signal: controller.signal,
                redirect: "error",
                cache: "no-store",
                referrerPolicy: "no-referrer",
                ...(body && {
                    method: "POST",
                    headers: { "Content-Type": "application/json" },
                    body: JSON.stringify(body),
                }),
            });
            if (probe) return response.ok;
            if (!response.ok) {
                const detail = await response.json().catch(() => ({}));
                throw Object.assign(Error(detail.error || "http_error"), { status: response.status });
            }
            return await response.json();
        } finally {
            clearTimeout(timer);
        }
    }

    async discover() {
        const config = await this.fetch("/api/v1/regions", 2500);
        this.canonical = baseUrl(config.canonical_base_url, this.secure, true) || this.canonical;
        const seen = new Set();
        const probes = await Promise.all(
            config.edges.map(async (edge) => {
                const base = baseUrl(edge?.api_base_url, this.secure);
                if (!base || seen.has(base)) return;
                seen.add(base);
                const start = performance.now();
                try {
                    if (await this.fetch(base + "/healthz", 2500, null, true)) {
                        return {
                            base: base === this.env.location.origin ? "" : base,
                            id: edge.id,
                            label: edge.label,
                            rtt_ms: performance.now() - start,
                        };
                    }
                } catch {
                    /* Failed probes never block the origin fallback. */
                }
            }),
        );
        this.edges = probes.filter(Boolean).sort((a, b) => a.rtt_ms - b.rtt_ms);
        this.active = this.edges[0]?.base || "";
    }

    async request(path, body, room = false, preferred) {
        const serial = ++this.serial;
        await this.ready;
        const choices = new Set([preferred ?? this.active]);
        if (room) {
            for (const edge of this.edges) choices.add(edge.base);
            choices.add("");
        }
        let failure;
        for (const base of choices) {
            try {
                const data = await this.fetch(base + "/api/v1/meetings" + path, 15000, body);
                if (serial === this.serial) this.active = base;
                return { data, base };
            } catch (error) {
                if ((error.status && error.status !== 404) || error instanceof SyntaxError) throw error;
                failure = error;
            }
        }
        throw failure;
    }

    invite(code) {
        return this.canonical + "/j/" + validCode(code);
    }

    socket(raw, base) {
        const edge = new URL(base || this.env.location.origin);
        const url = new URL(raw || "/api/v1/ws", edge);
        if (url.host === this.env.location.host || url.host === new URL(this.canonical).host) {
            url.protocol = edge.protocol;
            url.host = edge.host;
            url.port = edge.port;
        }
        url.protocol = url.protocol.replace("http", "ws");
        if (url.protocol !== "wss:" && (this.secure || url.protocol !== "ws:")) throw Error("invalid_ws");
        url.searchParams.delete("ticket");
        url.searchParams.delete("pwd");
        return url;
    }
}

function isPasscode(value) {
    return typeof value === "string" && /^[0-9]{6}$/.test(value);
}

function readResume(env, code) {
    try {
        const value = JSON.parse(env.sessionStorage.getItem("hm_s_" + code));
        if (value?.n && value.t) return { ...value, p: isPasscode(value.p) ? value.p : undefined };
    } catch {
        /* Storage can be unavailable in private windows. */
    }
}

function copyText(env, text) {
    if (env.navigator.clipboard?.writeText) return env.navigator.clipboard.writeText(text);
    const area = env.document.createElement("textarea");
    area.value = text;
    area.style.cssText = "position:fixed;opacity:0;pointer-events:none";
    env.document.body.append(area);
    try {
        area.select();
        if (!env.document.execCommand("copy")) throw Error("copy_failed");
    } finally {
        area.remove();
    }
}

// Route the test tone only to the captured stream, never to local speakers.
function addTestAudio(env, stream) {
    const Audio = env.AudioContext || env.webkitAudioContext;
    if (!Audio) return;
    let context, oscillator, destination, gain;
    let started = false;
    const release = () => {
        if (started) oscillator.stop();
        oscillator?.disconnect();
        gain?.disconnect();
        context?.close().catch(() => {});
    };
    try {
        context = new Audio();
        destination = context.createMediaStreamDestination();
        oscillator = context.createOscillator();
        gain = context.createGain();
        gain.gain.value = 0.02;
        oscillator.connect(gain);
        gain.connect(destination);
        oscillator.start();
        started = true;
        context.resume().catch(() => {});
        const track = destination.stream.getAudioTracks()[0];
        track.stopSimulation = release;
        stream.addTrack(track);
    } catch {
        // A simulated screen remains usable on browsers without Web Audio.
        destination?.stream.getAudioTracks()[0]?.stop();
        release();
    }
}

function syntheticVideo(env, screen, wantAudio) {
    const canvas = env.document.createElement("canvas");
    canvas.width = screen ? 1280 : 640;
    canvas.height = (canvas.width * 9) / 16;
    const ctx = canvas.getContext("2d");
    const draw = () => {
        ctx.fillStyle = screen ? "#09616F" : "#355DA0";
        ctx.fillRect(0, 0, canvas.width, canvas.height);
        ctx.fillStyle = "white";
        ctx.font = "28px sans-serif";
        ctx.fillText((screen ? "Screen " : "Camera ") + Date.now(), 24, 72);
    };
    draw();
    const stream = canvas.captureStream(15);
    const timer = setInterval(draw, 1000 / 15);
    stream.getVideoTracks()[0].stopSimulation = () => clearInterval(timer);
    if (wantAudio) addTestAudio(env, stream);
    return stream;
}

function stopTrack(track) {
    if (!track) return;
    track.onended = null;
    track.stopSimulation?.();
    track.stop();
}

export class MeetTransport {
    #creator = null;
    #passcodes = new Map();

    constructor(env, onEvent, onStream = () => {}, onReset = () => {}) {
        this.env = env;
        this.onEvent = onEvent;
        this.onStream = onStream;
        this.onReset = onReset;
        this.url = stripInvitePassword(env);
        this.api = new RegionalApi(env);
        this.sessionGen = 0;
        this.sequence = 0;
        this.epoch = 0;
        this.mediaSeq = { audio: 0, video: 0, screen: 0, screen_audio: 0 };
        this.local = { screen_audio: null };
        this.shareAudio = true;
        this.remote = new Map();
        this.peers = new Set();
        this.meters = new Map();
        this.devices = {};
        this.selected = {};
        this.quality = "auto";
        this.agents = Array.isArray(env.HAGENCY_PERSONAL_AGENTS)
            ? env.HAGENCY_PERSONAL_AGENTS.filter((x) => typeof x === "string" && x.trim())
            : [];
        env.navigator.mediaDevices?.addEventListener?.("devicechange", () => this.listDevices());
        env.addEventListener?.("pagehide", () => this.reset(false));
    }

    emit(evt, fields = {}) {
        this.onEvent({ ...fields, v: 1, evt, seq: ++this.sequence, session_gen: this.sessionGen });
    }

    toast(message, is_error = true) {
        this.emit("toast", { message, is_error });
    }

    command(c) {
        if (c?.v !== 1 || typeof c.cmd !== "string") return;
        const gen = c.session_gen ?? this.sessionGen;
        if (!Number.isSafeInteger(gen) || gen < this.sessionGen) return;
        if (gen !== this.sessionGen) {
            this.reset(false);
            this.sessionGen = gen;
        }
        const epoch = this.epoch;
        const fail = (error) => {
            if (this.epoch !== epoch) return;
            this.emit("api_error", {
                cmd: c.cmd,
                request_id: c.request_id,
                status: error.status || 0,
                message: String(error.message || error.name || "failed"),
            });
        };
        // Execute first. Wrapping the invocation in a promise loses activation.
        try {
            Promise.resolve(this.execute(c)).catch(fail);
        } catch (error) {
            fail(error);
        }
    }

    execute(c) {
        const { env } = this;
        const enabled = c.enabled ?? c.active ?? c.on ?? c.value;
        switch (c.cmd) {
            case "boot": {
                const code = digits(
                    this.url.pathname.match(/^\/j\/([^/]+)/)?.[1] || this.url.searchParams.get("code"),
                );
                const saved = readResume(env, code);
                let name, language;
                try {
                    language = env.localStorage.getItem("hm_lang");
                    name = env.localStorage.getItem("hm_name");
                } catch {}
                this.emit("init", {
                    code,
                    meeting_code: code,
                    display_name: saved?.n || name || "",
                    saved_passcode: saved?.p || "",
                    resume: !!saved,
                    language: language || env.navigator.language || "zh-CN",
                    personal_agents: this.agents,
                    canonical_base_url: this.api.canonical,
                });
                this.listDevices();
                return this.api.ready.then(() =>
                    this.emit("regions_resolved", {
                        canonical_base_url: this.api.canonical,
                        edges: this.api.edges.map(({ id, label, rtt_ms }) => ({ id, label, rtt_ms })),
                    }),
                );
            }
            case "set_route": {
                const code = c.meeting_code ?? c.code ?? c.path?.match(/^\/j\/([\d-]+)$/)?.[1];
                const path = code ? "/j/" + validCode(code) : "/";
                env.history.replaceState(null, "", path);
                return;
            }
            case "set_storage":
                if (!/^[a-z0-9_-]+$/i.test(c.key) || /pwd|pass|ticket|token/i.test(c.key)) return;
                return env.localStorage.setItem("hm_" + c.key, c.value);
            case "list_meetings":
            case "create_meeting":
            case "preview_meeting":
            case "join_meeting":
                return this.roomRequest(c);
            case "leave_meeting":
                return this.reset(true);
            case "set_mic":
                return this.capture("audio", enabled);
            case "set_camera":
                return this.capture("video", enabled);
            case "set_share_audio":
                this.shareAudio = Boolean(enabled);
                if (this.local.screen_audio) {
                    this.local.screen_audio.enabled = this.shareAudio;
                    this.mediaChanged();
                }
                return;
            case "start_screen_share":
                if (typeof c.share_audio === "boolean") this.shareAudio = c.share_audio;
                return this.capture("screen", true);
            case "stop_screen_share":
                return this.capture("screen", false);
            case "set_share_quality": {
                const mode = c.mode ?? c.quality;
                if (mode !== "auto" && !Object.hasOwn(tiers, mode)) throw Error("invalid_quality");
                this.quality = mode;
                this.rtc?.setQuality();
                return;
            }
            case "pick_device":
                return this.pickDevice(c);
            case "unlock_audio":
                return this.unlock();
            case "copy_text": {
                const text = c.text.replace(
                    /https?:\/\/[^\s/]+\/j\/([\d-]{9,11})(?:[?#][^\s]*)?/gi,
                    (_, code) => c.canonical_invite
                        ? "https://meeting.hagency.org/j/" + validCode(code)
                        : this.api.invite(code),
                );
                return copyText(env, text);
            }
            case "ws_signal":
                return this.send(c.signal ?? c.message);
            case "set_local_whisper":
                return this.whisper(enabled, c.agents);
            default:
                throw Error("unknown_command");
        }
    }

    publicMeeting(info) {
        const { pwd_token, ...clean } = info;
        if (clean.meeting_code) clean.join_url = this.api.invite(clean.meeting_code);
        return clean;
    }

    async roomRequest(c) {
        const epoch = this.epoch;
        const current = () => this.epoch === epoch;
        const reply = (evt, fields) => {
            if (current()) this.emit(evt, { request_id: c.request_id, ...fields });
        };
        if (c.cmd === "list_meetings") {
            const { data } = await this.api.request("");
            return reply("meetings_listed", { meetings: data.map((m) => this.publicMeeting(m)) });
        }
        if (c.cmd === "create_meeting") {
            this.#creator = null;
            const {
                title,
                host_display_name,
                passcode,
                host_passcode,
                guest_join_policy,
                scheduled_start_ms,
                scheduled_end_ms,
            } = c.request ?? c.body ?? c;
            const { data, base } = await this.api.request("", {
                title,
                host_display_name,
                passcode,
                host_passcode,
                guest_join_policy,
                scheduled_start_ms,
                scheduled_end_ms,
            });
            if (!current()) return;
            if (isPasscode(data.passcode)) this.#passcodes.set(data.meeting_code, data.passcode);
            this.#creator = {
                code: data.meeting_code,
                token: data.pwd_token,
                base,
                expires: Date.now() + 60_000,
            };
            return reply("meeting_created", { meeting: this.publicMeeting(data) });
        }
        const code = validCode(c.meeting_code ?? c.code);
        const path = "/" + code + "/";
        if (c.cmd === "preview_meeting") {
            const { data } = await this.api.request(path + "preview", undefined, true);
            return reply("meeting_preview", { meeting: this.publicMeeting(data) });
        }
        // Only the immediate create -> join transition may claim an anonymous host.
        const creator = this.#creator;
        this.#creator = null;
        const token = creator?.code === code && Date.now() < creator.expires && creator.token;
        const saved = (c.use_resume ?? c.resume) === false ? null : readResume(this.env, code);
        const name = c.display_name || saved?.n;
        const resume = !token && saved?.t;
        const body = { display_name: name };
        if (token) body.pwd_token = token;
        else if (resume) body.resume_ticket = resume;
        else body.passcode = c.passcode;
        const route = token ? "join" : resume ? "guest-join" : "join-guest";
        const attempt = (this.joinAttempt = Symbol());
        try {
            const { data, base } = await this.api.request(
                path + route,
                body,
                true,
                token ? creator.base : undefined,
            );
            if (!current() || this.joinAttempt !== attempt) return;
            this.code = code;
            this.name = name;
            // Only a passcode actually submitted for admission can be verified.
            // Creator and resume requests authenticate with separate credentials.
            this.connect(data, base, body.passcode);
        } catch (error) {
            if (!current() || this.joinAttempt !== attempt) return;
            if (resume && [401, 403, 404].includes(error.status)) this.forget(code);
            throw error;
        }
    }

    forget(code) {
        this.#passcodes.delete(code);
        try {
            this.env.sessionStorage.removeItem("hm_s_" + code);
        } catch {}
    }

    send(signal) {
        if (this.ws?.readyState === 1) this.ws.send(JSON.stringify(signal));
    }

    connect(result, base, passcode) {
        this.closeSocket();
        const waiting = result.state === "waiting";
        const ticket = waiting ? result.wait_ticket : result.session_ticket;
        if (!ticket) throw Error("missing_ticket");
        const socket = (this.ws = new this.env.WebSocket(this.api.socket(result.ws_url, base)));
        const meeting_code = this.code;
        const state = (state) => this.emit("ws_state", { state, meeting_code });
        state("connecting");
        const fail = () => {
            if (this.ws !== socket) return;
            this.reset(false);
            state("disconnected");
        };
        this.authTimer = setTimeout(fail, 18000);
        socket.onclose = socket.onerror = fail;
        socket.onopen = () => {
            if (socket !== this.ws) return;
            this.send({ type: "auth", session_ticket: ticket });
            this.ping = setInterval(() => this.send({ type: "ping", ts_ms: Date.now() }), 25000);
            if (waiting) {
                clearTimeout(this.authTimer);
                state("waiting");
            }
        };
        socket.onmessage = ({ data }) => {
            if (socket !== this.ws) return;
            let message;
            try {
                message = JSON.parse(data);
            } catch {
                return;
            }
            if (message.type === "waiting_room_decision") {
                if (!message.admitted) {
                    this.reset(true);
                    return state("rejected");
                }
                if (!message.session_ticket) return fail();
                return this.connect(
                    { ...result, state: "joined", session_ticket: message.session_ticket },
                    base,
                    passcode,
                );
            }
            if (message.type === "welcome") {
                if (this.rtc) return;
                clearTimeout(this.authTimer);
                this.self = message.self_peer_id;
                for (const p of message.participants || []) this.peers.add(p.peer_id);
                this.role = message.participants?.find((p) => p.peer_id === this.self)?.role;
                try {
                    this.rtc = new RtcSession(
                        this,
                        message.ice_servers?.length ? message.ice_servers : result.ice_servers || [],
                    );
                } catch {
                    this.toast("WebRTC unavailable");
                    return fail();
                }
                if (isPasscode(passcode)) this.#passcodes.set(meeting_code, passcode);
                const saved = readResume(this.env, meeting_code);
                try {
                    this.env.sessionStorage.setItem(
                        "hm_s_" + meeting_code,
                        JSON.stringify({
                            t: ticket,
                            n: this.name,
                            p: this.#passcodes.get(meeting_code) || saved?.p || undefined,
                        }),
                    );
                } catch {}
                state("connected");
                this.mediaChanged();
            }
            if (message.meeting) message.meeting = this.publicMeeting(message.meeting);
            if (["ice_candidate", "sdp_answer", "sdp_offer"].includes(message.type))
                this.rtc?.signal(message);
            if (message.type === "peer_joined") this.peers.add(message.participant.peer_id);
            if (message.type === "peer_left") {
                this.peers.delete(message.peer_id);
                this.dropPeer(message.peer_id);
            }
            if (message.type === "peer_media_updated" && message.peer_id === this.self) {
                if (message.unmute_blocked) this.capture("audio", false);
                if (this.local.screen && message.screen_sharing === false) this.capture("screen", false);
            }
            if (message.type === "peer_role_updated" && message.peer_id === this.self)
                this.role = message.role;
            if (message.type === "peer_agents_updated" && message.peer_id === this.self && this.recognition) {
                this.recipients = this.recipients.filter((name) => message.personal_agents?.includes(name));
                if (!this.recipients.length) this.whisper(false);
            }
            if (message.type === "host_control_applied") {
                const cmd = message.command;
                if (cmd.action === "set_guest_screen_share" && !cmd.allowed && this.role === "guest")
                    this.capture("screen", false);
                if (
                    (cmd.action === "mute_all" &&
                        this.self !== message.by_peer_id &&
                        !["host", "co_host"].includes(this.role)) ||
                    (cmd.peer_id === this.self &&
                        (cmd.action === "mute_peer" ||
                            (cmd.action === "set_peer_unmute_allowed" && !cmd.allow_self_unmute)))
                )
                    this.capture("audio", false);
            }
            this.emit("ws_event", { message });
            if (
                message.type === "meeting_ended" ||
                message.type === "kicked" ||
                (message.type === "peer_left" && message.peer_id === this.self)
            ) {
                this.reset(true);
                state("closed");
            }
        };
    }

    closeSocket() {
        clearInterval(this.ping);
        clearTimeout(this.authTimer);
        if (this.ws) {
            const ws = this.ws;
            this.ws = null;
            ws.onopen = ws.onclose = ws.onerror = ws.onmessage = null;
            ws.close();
        }
        this.rtc?.close();
        this.rtc = null;
        this.self = this.role = null;
        this.peers.clear();
        for (const key of [...this.remote.keys()]) this.removeRemote(key);
    }

    reset(forget) {
        ++this.epoch;
        if (forget) this.#creator = null;
        if (forget && this.code) this.forget(this.code);
        this.closeSocket();
        this.whisper(false);
        for (const kind of Object.keys(this.mediaSeq)) {
            this.mediaSeq[kind]++;
            this.replace(kind, null);
        }
        this.audio?.close().catch(() => {});
        this.audio = this.self = this.code = null;
        this.onReset();
    }

    async listDevices() {
        const epoch = this.epoch;
        const devices = (await this.env.navigator.mediaDevices?.enumerateDevices?.().catch(() => [])) || [];
        if (epoch !== this.epoch) return;
        let language;
        try {
            language = this.env.localStorage?.getItem?.("hm_lang");
        } catch {
            // WebViews may deny storage before permission is granted.
        }
        const labels = /^zh\b/i.test(language || this.env.navigator?.language || "zh-CN")
            ? { audio: "麦克风", video: "摄像头", speaker: "扬声器" }
            : { audio: "Microphone", video: "Camera", speaker: "Speaker" };
        const groups = {};
        for (const [kind, type] of Object.entries({
            audio: "audioinput",
            video: "videoinput",
            speaker: "audiooutput",
        })) {
            this.devices[kind] = devices.filter((d) => d.kind === type);
            groups[kind] = this.devices[kind].map((d, i) => d.label?.trim() || labels[kind] + " " + (i + 1));
        }
        this.emit("devices_updated", {
            devices: groups,
            microphones: groups.audio,
            cameras: groups.video,
            speakers: groups.speaker,
        });
    }

    pickDevice(c) {
        const kind = { microphone: "audio", camera: "video", speaker: "speaker" }[c.kind] || c.kind;
        const id = this.devices[kind]?.[c.index]?.deviceId;
        if (id == null) throw Error("device_not_found");
        this.selected[kind] = id;
        if (kind === "speaker") {
            return Promise.all([...this.remote.values()].map((r) => r.audio?.setSinkId?.(id)));
        }
        if (this.local[kind]) return this.capture(kind, true);
    }

    unlock() {
        const Audio = this.env.AudioContext || this.env.webkitAudioContext;
        try {
            if (Audio) this.audio ||= new Audio();
            this.audio?.resume().catch(() => {});
        } catch {
            /* Capture can still work without a meter. */
        }
        for (const [key, { audio, track }] of this.remote) {
            if (!audio) continue;
            audio.play().catch((err) => {
                if (err.name === "NotAllowedError" && this.remote.get(key)?.audio === audio)
                    this.emit("audio_state", { audio_blocked_autoplay: true });
            });
            if (!this.meters.has(key)) this.measure(key, track);
        }
    }

    measure(key, track) {
        // A presentation soundtrack must never trigger a user's speaking ring.
        if (this.remote.get(key)?.screen) return;
        const prev = this.meters.get(key);
        if (prev) {
            prev.source.disconnect();
            this.meters.delete(key);
        }
        if (track && this.audio) {
            const analyser = this.audio.createAnalyser();
            analyser.fftSize = 1024;
            const source = this.audio.createMediaStreamSource(new this.env.MediaStream([track]));
            source.connect(analyser);
            this.meters.set(key, { analyser, source, samples: new Float32Array(analyser.fftSize) });
        }
        if (!this.meters.size) {
            clearInterval(this.meterTimer);
            this.meterTimer = null;
        } else
            this.meterTimer ||= setInterval(() => {
                const levels = Object.create(null);
                for (const [key, { analyser, samples }] of this.meters) {
                    analyser.getFloatTimeDomainData(samples);
                    let energy = 0;
                    for (const sample of samples) energy += sample * sample;
                    levels[key === "local" ? this.self || key : key.slice(6)] = Math.min(
                        1,
                        4 * Math.sqrt(energy / samples.length),
                    );
                }
                this.emit("speaking_levels", { levels });
            }, 120);
    }

    async capture(kind, enabled) {
        const seq = ++this.mediaSeq[kind];
        if (!enabled) {
            this.replace(kind, null);
            return;
        }
        if (kind === "audio" && this.recognition) throw Error("private_whisper_active");
        const md = this.env.navigator.mediaDevices;
        const display = kind === "screen";
        const wantAudio = display && Boolean(this.shareAudio);
        if (!display) this.unlock();
        const simulated =
            kind !== "audio" && this.url.searchParams.get(display ? "simscreen" : "simcam") === "1";
        const options =
            kind === "audio"
                ? { echoCancellation: true, autoGainControl: true, noiseSuppression: true }
                : { width: { ideal: 1280 }, height: { ideal: 720 }, frameRate: { ideal: 30, max: 30 } };
        if (this.selected[kind]) options.deviceId = { exact: this.selected[kind] };
        let stream;
        try {
            // Both permission APIs are entered in the synchronous command stack.
            stream = simulated
                ? syntheticVideo(this.env, display, wantAudio)
                : display
                  ? await md.getDisplayMedia({
                        video: {
                            cursor: "always",
                            width: { ideal: 2560, max: 2560 },
                            height: { ideal: 1440, max: 1600 },
                            frameRate: { ideal: 60, max: 60 },
                        },
                        audio: wantAudio
                            ? {
                                  echoCancellation: false,
                                  noiseSuppression: false,
                                  autoGainControl: false,
                                  suppressLocalAudioPlayback: false,
                              }
                            : false,
                        systemAudio: wantAudio ? "include" : "exclude",
                    })
                  : await md.getUserMedia({ [kind]: options });
        } catch (error) {
            if (seq !== this.mediaSeq[kind]) return;
            if (!display || !["OverconstrainedError", "TypeError", "NotSupportedError"].includes(error.name))
                throw error;
            stream = await md.getDisplayMedia({ video: true, audio: wantAudio });
            await stream
                .getVideoTracks()[0]
                ?.applyConstraints?.({
                    width: { max: 2560 },
                    height: { max: 1600 },
                    frameRate: { max: 60 },
                })
                .catch(() => {});
        }
        const track = display ? stream.getVideoTracks()[0] : stream.getTracks().find((t) => t.kind === kind);
        if (seq !== this.mediaSeq[kind] || !track || track.readyState === "ended") {
            for (const t of stream.getTracks()) stopTrack(t);
            if (seq !== this.mediaSeq[kind]) return;
            throw Error("capture_ended");
        }
        // The picker can return video only. Recheck the preference in case
        // audio was disabled while permission was pending.
        let audio = wantAudio ? stream.getAudioTracks()[0] || null : null;
        if (audio?.readyState === "ended") audio = null;
        if (audio) audio.enabled = this.shareAudio;
        for (const t of stream.getTracks()) if (t !== track && t !== audio) stopTrack(t);
        this.replace(kind, track, audio);
        if (!display) this.listDevices();
    }

    replace(kind, track, screenAudio = null) {
        // Install/tear down both halves before publishing one coherent state.
        // An independent audio end never tears down the presentation video.
        const changed = this.bindTrack(kind, track);
        const audioChanged = kind === "screen" && this.bindTrack("screen_audio", screenAudio);
        if (changed || audioChanged) this.mediaChanged();
    }

    bindTrack(kind, track) {
        const prev = this.local[kind];
        if ((!prev && !track) || prev === track) return false;
        stopTrack(prev);
        this.local[kind] = track;
        if (track)
            track.onended = () => {
                if (track === this.local[kind]) this.capture(kind, false);
            };
        if (kind === "audio") this.measure("local", track);
        else if (kind !== "screen_audio")
            this.video(kind === "screen" ? "local-screen" : "local", track, "local", kind === "screen");
        this.rtc?.replace(kind);
        return true;
    }

    mediaChanged() {
        const state = {
            audio_muted: !this.local.audio?.enabled,
            video_muted: !this.local.video,
            screen_sharing: !!this.local.screen,
        };
        if (this.self) this.send({ type: "update_media_state", ...state });
        this.emit("local_media_changed", {
            ...state,
            microphone: !state.audio_muted,
            camera: !state.video_muted,
            sharing: state.screen_sharing,
            screen_audio: Boolean(this.local.screen_audio?.enabled),
        });
    }

    video(key, track, peer, screen) {
        this.onStream(key, track ? new this.env.MediaStream([track]) : null);
        this.emit(track ? "video_stream_ready" : "video_stream_removed", {
            stream_key: key,
            peer_id: peer,
            is_screen_share: screen,
            local: peer === "local",
        });
    }

    receive(track, peer, screen) {
        const audio = track.kind === "audio" ? this.env.document.createElement("audio") : null;
        const key = (audio ? "audio:" : "") + peer + (screen ? "-screen" : "");
        this.removeRemote(key);
        this.remote.set(key, { peer, track, screen, audio });
        track.onended = () => {
            if (this.remote.get(key)?.track === track) this.removeRemote(key);
        };
        if (audio) {
            audio.autoplay = true;
            audio.srcObject = new this.env.MediaStream([track]);
            if (this.selected.speaker) audio.setSinkId?.(this.selected.speaker).catch(() => {});
            audio.play().catch((err) => {
                if (err.name === "NotAllowedError" && this.remote.get(key)?.audio === audio)
                    this.emit("audio_state", { audio_blocked_autoplay: true });
            });
            this.measure(key, track);
        } else this.video(key, track, peer, screen);
    }

    removeRemote(key) {
        const r = this.remote.get(key);
        if (!r) return;
        this.remote.delete(key);
        r.track.onended = null;
        if (r.audio) {
            r.audio.pause();
            r.audio.srcObject = null;
            this.measure(key, null);
        } else this.video(key, null, r.peer, r.screen);
    }

    dropPeer(peer) {
        for (const [key, r] of this.remote) if (r.peer === peer) this.removeRemote(key);
    }

    // Browser-local voice input only. Never connect it to an RTP sender, and
    // require a deliberate new mic action to resume public audio.
    whisper(enabled, selected = this.agents) {
        const previous = this.recognition;
        this.recognition = null;
        previous?.abort();
        if (!enabled) return;
        // Invalidate even pending permission requests before testing availability.
        this.capture("audio", false);
        const Recognition = this.env.SpeechRecognition || this.env.webkitSpeechRecognition;
        this.recipients = this.agents.filter((name) => Array.isArray(selected) && selected.includes(name));
        if (!this.recipients.length || !Recognition) throw Error("whisper_unavailable");
        const speech = (this.recognition = new Recognition());
        speech.onresult = (e) => {
            if (this.recognition !== speech) return;
            this.env.dispatchEvent(
                new this.env.CustomEvent("hagency-whisper", {
                    detail: { text: e.results[e.resultIndex][0].transcript, agents: [...this.recipients] },
                }),
            );
        };
        speech.onend = () => {
            if (this.recognition === speech) this.recognition = null;
        };
        try {
            speech.start();
        } catch (error) {
            this.recognition = null;
            throw error;
        }
    }
}

const tiers = {
    ultra: { width: 2560, height: 1440, fps: 60, bitrate: 12_000_000 },
    fhd: { width: 1920, height: 1080, fps: 60, bitrate: 6_000_000 },
    hd: { width: 1280, height: 720, fps: 30, bitrate: 2_200_000 },
};

export function screenEncoding(track, tier) {
    const { width = 0, height = 0 } = track.getSettings();
    const preset = tiers[tier];
    return {
        maxFramerate: preset.fps,
        maxBitrate: preset.bitrate,
        scaleResolutionDownBy: Math.max(1, width / preset.width, height / preset.height),
    };
}

export class ScreenAdaptation {
    constructor() {
        this.poor = this.strained = this.good = this.excellent = 0;
    }
    next(tier, rtt, loss, screenLoss) {
        const valid = Number.isFinite(screenLoss) && Number.isFinite(rtt);
        if (Number.isFinite(screenLoss)) loss = Math.max(loss, screenLoss);
        this.poor = rtt > 180 || loss > 3 ? this.poor + 1 : 0;
        this.strained = rtt > 90 || loss > 1.2 ? this.strained + 1 : 0;
        this.good = valid && rtt <= 140 && loss < 2 ? this.good + 1 : 0;
        this.excellent = valid && rtt <= 75 && loss < 0.8 ? this.excellent + 1 : 0;
        if (this.poor >= 2) return "hd";
        if (this.strained >= 2 && tier === "ultra") return "fhd";
        if (this.excellent >= 6) return "ultra";
        if (this.good >= 6 && tier === "hd") return "fhd";
        return tier;
    }
}

// Sort primaries stably, then attach any RTX payloads to their apt.
// Browser capabilities may expose a single generic RTX without payload IDs.
function videoOrder(items, id, h264, fmtp) {
    const rank = (item) => {
        if (!h264(item)) return 4;
        const line = fmtp(item);
        if (!/packetization-mode=1\b/i.test(line)) return 3;
        return /profile-level-id=42e0/i.test(line) ? 0 : /profile-level-id=4200/i.test(line) ? 1 : 2;
    };
    const order = [...items].sort((a, b) => rank(a) - rank(b));
    const base = (item) => {
        const apt = /\bapt=(\d+)/i.exec(fmtp(item))?.[1];
        return (apt && items.find((c) => String(id(c)) === apt)) || item;
    };
    return [...order].sort((a, b) => order.indexOf(base(a)) - order.indexOf(base(b)));
}
function preferH264(slot, window) {
    try {
        const codecs =
            window.RTCRtpReceiver?.getCapabilities?.("video")?.codecs ||
            window.RTCRtpSender?.getCapabilities?.("video")?.codecs ||
            [];
        slot.setCodecPreferences(
            videoOrder(
                codecs,
                (c) => c.preferredPayloadType ?? c.payloadType,
                (c) => /^video\/H264$/i.test(c.mimeType),
                (c) => c.sdpFmtpLine,
            ),
        );
    } catch {} // describe() applies the same order even if this API rejects it.
}
export function preferVideoSdp(part) {
    const formats = {},
        h264 = {};
    for (const [, pt, line] of part.matchAll(/^a=fmtp:(\d+) (.*)/gm)) formats[pt] = line;
    for (const [, pt] of part.matchAll(/^a=rtpmap:(\d+) H264\//gim)) h264[pt] = true;
    return part.replace(
        /^(video \S+ \S+ )(.+)/,
        (_, prefix, ids) =>
            prefix +
            videoOrder(
                ids.trim().split(/\s+/),
                (pt) => pt,
                (pt) => h264[pt],
                (pt) => formats[pt],
            ).join(" "),
    );
}
// A remote-inbound timestamp tracks the last RTCP report, which may be
// reused across polls. Do not infer zero loss from a missing or stale report.
function presentationLoss(stats, last, slot, local) {
    const track = slot?.sender.track;
    if (!last || !track || track !== local.screen) return;
    for (const out of stats.values()) {
        if (out.type !== "outbound-rtp" || out.kind === "audio") continue;
        const source = out.trackIdentifier ?? stats.get(out.mediaSourceId)?.trackIdentifier;
        if (source != null ? source !== track.id : slot.mid == null || slot.mid !== out.mid) continue;
        const prior = last.get(out.id);
        if (!(out.timestamp > prior?.timestamp) || prior.ssrc !== out.ssrc) continue;
        const packets = out.packetsSent - prior.packetsSent;
        if (!(packets > 0 || out.bytesSent > prior.bytesSent)) continue;
        const remote =
            stats.get(out.remoteId) ||
            [...stats.values()].find(
                (r) =>
                    r.type === "remote-inbound-rtp" &&
                    (r.localId === out.id || (out.ssrc != null && r.ssrc === out.ssrc)),
            );
        if (remote?.type !== "remote-inbound-rtp") continue;
        const old = last.get(remote.id);
        if (!old || old.ssrc !== remote.ssrc || !(remote.timestamp > old.timestamp)) continue;
        if (remote.reportsReceived != null && !(remote.reportsReceived > old.reportsReceived)) continue;
        if (Number.isFinite(remote.fractionLost)) return 100 * remote.fractionLost;
        if (packets > 0) return (100 * Math.max(0, remote.packetsLost - old.packetsLost)) / packets;
    }
}

export function labelSdp(sdp, slots, peer) {
    if (!/^[\w.-]+$/.test(peer)) throw Error("invalid_peer");
    return sdp
        .split("\nm=")
        .map((part, i) => {
            if (!i) return part;
            if (part.startsWith("video ")) part = preferVideoSdp(part);
            const mid = part.match(/^a=mid:(\S+)/m)?.[1];
            const kind = Object.keys(slots).find((k) => slots[k].mid === mid);
            if (!kind) return part;
            const stream = peer + (kind === "screen" || kind === "screen_audio" ? "-screen" : "");
            let lines = "";
            if (kind === "screen" && !part.includes("a=content:slides")) lines += "a=content:slides\r\n";
            if (!part.includes("a=msid:") && slots[kind].sender.track) {
                lines += "a=msid:" + stream + " " + slots[kind].sender.track.id + "\r\n";
            }
            return part
                .replace(/^(a=mid:\S+\r?\n)/m, "$1" + lines)
                .replace(/^(a=(?:ssrc:\d+ )?msid:)\S+/gm, "$1" + stream);
        })
        .join("\nm=");
}

// Trickle can precede an offer, including an ICE restart. Match the addressed
// media section, not just any ufrag present in a bundled SDP.
function iceGeneration(sdp, ice) {
    if (!sdp) return;
    const [session, ...media] = sdp.split("\nm=");
    const section =
        ice.sdpMid != null
            ? media.find((m) => m.match(/^a=mid:(\S+)/m)?.[1] === ice.sdpMid)
            : media[ice.sdpMLineIndex];
    if (!section) return;
    const ufrag = (s) => s.match(/^a=ice-ufrag:(\S+)/m)?.[1];
    return ufrag(section) || ufrag(session);
}

export class RtcSession {
    constructor(host, iceServers) {
        this.host = host;
        this.pc = new host.env.RTCPeerConnection({ iceServers });
        this.slots = {};
        this.pending = [];
        this.chain = Promise.resolve();
        this.setQuality();
        const participant = new host.env.MediaStream();
        const presentation = new host.env.MediaStream();
        for (const kind of ["audio", "video", "screen", "screen_audio"]) {
            const audio = kind === "audio" || kind === "screen_audio";
            const stream = kind === "screen" || kind === "screen_audio" ? presentation : participant;
            const transceiver = this.pc.addTransceiver(host.local[kind] || (audio ? "audio" : "video"), {
                direction: "sendonly",
                streams: [stream],
            });
            this.slots[kind] = transceiver;
            if (!audio) preferH264(transceiver, host.env);
        }
        this.pc.onnegotiationneeded = () =>
            this.enqueue(async () => {
                if (this.pc.signalingState === "stable") await this.describe(await this.pc.createOffer());
            });
        this.pc.onicecandidate = ({ candidate: c }) => {
            if (!c || this.closed) return;
            const sdp = this.pc.localDescription?.sdp;
            const current = iceGeneration(sdp, c);
            if (!sdp || (c.usernameFragment && current && c.usernameFragment !== current)) return;
            const ufrag = c.usernameFragment || current;
            const candidate =
                ufrag && !/\bufrag /.test(c.candidate) ? c.candidate + " ufrag " + ufrag : c.candidate;
            host.send({
                type: "ice_candidate",
                candidate,
                sdp_mid: c.sdpMid,
                sdp_mline_index: c.sdpMLineIndex,
            });
        };
        this.pc.ontrack = ({ track, streams, transceiver }) => {
            if (this.closed) return;
            const id = streams[0]?.id || track.id;
            // Some SFUs append a track suffix. Prefer the longest roster ID
            // to avoid confusing peers whose IDs share a prefix.
            let owner = "";
            for (const peer of host.peers) {
                if (peer.length > owner.length && (id === peer || id.startsWith(peer + "-"))) owner = peer;
            }
            const peer = owner || id.replace(/-screen$/, "");
            const screen =
                /^-screen(?:-|$)/.test(id.slice(peer.length)) || !!this.slides?.has(transceiver.mid);
            if (peer && peer !== host.self) host.receive(track, peer, screen);
        };
        this.pc.onconnectionstatechange = () => {
            if (this.closed) return;
            const state = this.pc.connectionState;
            host.emit("ws_state", { state: "connected", rtc_state: state });
            if (state === "failed") this.pc.restartIce?.();
        };
        this.timer = setInterval(() => this.sample(), 1000);
    }

    close() {
        this.closed = true;
        clearInterval(this.timer);
        this.pending.length = 0;
        this.pc.close();
    }

    enqueue(task) {
        this.chain = this.chain
            .then(() => !this.closed && task())
            .catch(() => {
                if (!this.closed) this.host.toast("WebRTC negotiation failed");
            });
        return this.chain;
    }

    async describe(description) {
        if (this.closed) return;
        await this.pc.setLocalDescription(description);
        if (this.closed) return;
        const { type, sdp } = this.pc.localDescription;
        this.host.send({ type: "sdp_" + type, sdp: labelSdp(sdp, this.slots, this.host.self) });
        await this.tune("screen");
    }

    signal(msg) {
        return this.enqueue(async () => {
            const pc = this.pc;
            if (msg.type === "ice_candidate") {
                const ice = {
                    candidate: msg.candidate,
                    sdpMid: msg.sdp_mid,
                    sdpMLineIndex: msg.sdp_mline_index,
                    usernameFragment: msg.username_fragment || msg.candidate.match(/\bufrag\s+(\S+)/)?.[1],
                };
                const current = iceGeneration(pc.remoteDescription?.sdp, ice);
                if (current && (!ice.usernameFragment || ice.usernameFragment === current)) {
                    await pc.addIceCandidate(ice);
                } else {
                    if (this.pending.length >= 256) this.pending.shift();
                    this.pending.push(ice);
                }
                return;
            }
            const offer = msg.type === "sdp_offer";
            if (!offer && pc.signalingState !== "have-local-offer") return;
            if (offer && pc.signalingState === "have-local-offer")
                await pc.setLocalDescription({ type: "rollback" });
            this.slides = new Set(
                msg.sdp
                    .split("\nm=")
                    .filter((p) => p.includes("a=content:slides"))
                    .map((p) => p.match(/^a=mid:(\S+)/m)?.[1])
                    .filter(Boolean),
            );
            await pc.setRemoteDescription({ type: offer ? "offer" : "answer", sdp: msg.sdp });
            if (offer) await this.describe(await pc.createAnswer());
            for (const ice of this.pending.splice(0)) {
                const current = iceGeneration(msg.sdp, ice);
                if (current && (!ice.usernameFragment || ice.usernameFragment === current)) {
                    await pc.addIceCandidate(ice).catch(() => {});
                } else if (ice.usernameFragment) this.pending.push(ice);
            }
            await this.tune("video");
            await this.tune("screen");
        });
    }

    replace(kind) {
        if (kind === "screen") {
            this.last = this.applied = null;
            this.setQuality();
        }
        return this.enqueue(async () => {
            const track = this.host.local[kind];
            const slot = this.slots[kind];
            try {
                await slot.sender.replaceTrack(track);
                if (track?.kind === "video") await this.tune(kind);
            } catch (error) {
                if (!this.closed && track && track === this.host.local[kind]) this.host.replace(kind, null);
                throw error;
            }
        });
    }

    setQuality() {
        this.adaptation = new ScreenAdaptation();
        this.target = this.host.quality === "auto" ? this.applied?.tier || "ultra" : this.host.quality;
        this.retry = this.delay = 0;
        if (this.slots.screen) this.enqueue(() => this.tune("screen"));
    }

    async tune(kind) {
        const sender = this.slots[kind].sender,
            track = sender.track;
        if (!track || this.closed || track !== this.host.local[kind]) return;
        const screen = kind === "screen",
            tier = this.target;
        const { width, height } = track.getSettings();
        const size = width + "x" + height;
        if (screen) {
            this.size = size;
            if (this.applied?.track === track && this.applied.tier === tier && this.applied.size === size)
                return;
        }
        try {
            const params = sender.getParameters();
            if (!params.encodings?.length) throw Error("pending");
            for (const enc of params.encodings)
                Object.assign(
                    enc,
                    screen ? screenEncoding(track, tier) : { maxFramerate: 30, maxBitrate: 2_000_000 },
                );
            if (screen) params.degradationPreference = "balanced";
            await sender.setParameters(params);
            if (screen && !this.closed && track === this.host.local.screen) {
                this.applied = { track, tier, size };
                this.delay = this.retry = 0;
            }
        } catch {
            if (screen && !this.closed && tier === this.target && track === this.host.local.screen) {
                this.delay = this.retry < 4 ? 2 ** this.retry++ : 0;
            }
        }
    }

    async sample() {
        if (this.sampling || this.closed) return;
        this.sampling = true;
        const screen = this.host.local.screen;
        try {
            const stats = await this.pc.getStats();
            if (this.closed || screen !== this.host.local.screen) return;
            const { quality, screenLoss } = networkQuality(
                stats,
                this.last,
                this.slots.screen,
                this.host.local,
            );
            this.last = stats;
            this.host.emit("network_quality", { ...quality, active_tier: this.applied?.tier });
            if (!screen) return;
            const { width, height } = screen.getSettings();
            const next =
                this.host.quality === "auto"
                    ? this.adaptation.next(
                          this.target,
                          quality.rtt_ms,
                          Math.max(quality.loss_up_pct, quality.loss_down_pct),
                          screenLoss,
                      )
                    : this.target;
            if (next !== this.target || this.size !== width + "x" + height) {
                this.target = next;
                this.retry = this.delay = 0;
                this.enqueue(() => this.tune("screen"));
            } else if (this.delay > 0 && --this.delay === 0) this.enqueue(() => this.tune("screen"));
        } catch {
            this.adaptation = new ScreenAdaptation();
        } finally {
            this.sampling = false;
        }
    }
}

export function networkQuality(stats, last, slot, local) {
    let pair,
        fallback,
        jitter = 0,
        tx = 0,
        rx = 0,
        sent = 0,
        received = 0,
        lost = 0,
        remoteLost = 0,
        video,
        fps;
    for (const r of stats.values()) {
        const old = last?.get(r.id);
        const delta = (k) => Math.max(0, r[k] - old?.[k] || 0);
        const elapsed = r.timestamp - old?.timestamp;
        const rate = (k, scale = 0.008) => (elapsed > 0 ? (delta(k) * scale) / elapsed : 0);
        switch (r.type) {
            case "transport":
                pair ||= stats.get(r.selectedCandidatePairId);
                break;
            case "candidate-pair":
                if (r.nominated && r.state === "succeeded") fallback = r;
                break;
            case "outbound-rtp":
                tx += rate("bytesSent");
                if (elapsed > 0) sent += delta("packetsSent");
                break;
            case "remote-inbound-rtp":
                remoteLost += delta("packetsLost");
                break;
            case "inbound-rtp":
                rx += rate("bytesReceived");
                received += delta("packetsReceived");
                lost += delta("packetsLost");
                jitter = Math.max(jitter, r.jitter || 0);
                break;
        }
        if (
            (r.type === "inbound-rtp" || r.type === "outbound-rtp") &&
            r.frameWidth > (video?.frameWidth || 0)
        ) {
            video = r;
            fps =
                r.framesPerSecond ?? rate(r.framesDecoded == null ? "framesEncoded" : "framesDecoded", 1000);
        }
    }
    pair ||= fallback;
    const rtt = pair?.currentRoundTripTime;
    const up = Math.min(100, (100 * remoteLost) / (sent || 1)),
        down = (100 * lost) / (received + lost || 1);
    const loss = Math.max(up, down);
    const quality = {
        bars:
            rtt == null
                ? 0
                : rtt > 0.3 || loss > 8
                  ? 1
                  : rtt > 0.18 || loss > 3
                    ? 2
                    : rtt > 0.09 || loss > 1.2
                      ? 3
                      : 4,
        rtt_ms: rtt == null ? null : Math.round(1000 * rtt),
        jitter_ms: Math.round(jitter * 1000),
        loss_up_pct: up,
        loss_down_pct: down,
        bitrate_up_kbps: Math.round(tx * 1000),
        bitrate_down_kbps: Math.round(rx * 1000),
        width: video?.frameWidth || 0,
        height: video?.frameHeight || 0,
        fps: Math.round(fps || 0),
        transport: stats.get(pair?.localCandidateId)?.protocol?.toUpperCase() || "",
    };
    return { quality, screenLoss: presentationLoss(stats, last, slot, local) };
}
