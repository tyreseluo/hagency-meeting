// Ship beside cargo makepad's makepad_platform/ directory.
import { WasmWebGL } from "./makepad_platform/web_gl.js";
import { MeetTransport, stripInvitePassword } from "./rtc_transport.js";

if (typeof window !== "undefined") stripInvitePassword(window);

// makepad-live-id 378947cbe: low word first. The dispatcher indexes by lo.
export const COMMAND_ID = [2500296360, 15548];
export const EVENT_ID = [2877261108, 5965];
const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true });

export function registerMeetMessages({ FromWasmMsg, ToWasmMsg }) {
    FromWasmMsg.prototype[COMMAND_ID[0]] = function () {
        const app = this.app;
        const { u32 } = app;
        const data = {
            ptr: u32[this.u32_offset++],
            len: u32[this.u32_offset++],
            capacity: u32[this.u32_offset++],
        };
        let command;
        try {
            // decode makes a JS string before Rust reclaims the Vec. Shared
            // Wasm memories need a private copy on some TextDecoder engines.
            command = JSON.parse(decoder.decode(app.clone_data_u8(data)));
        } catch {
            return;
        } finally {
            app.free_data_u8(data);
        }
        app.FromWasmMeetCommand(command);
    };
    ToWasmMsg.prototype.ToWasmMeetEvent = function (bytes) {
        // to_wasm.rs writes the absolute u64 end index, including the header.
        // push_data_u8 transfers (ptr,len) with cap=len, not a third word.
        this.reserve_u32(6);
        const app = this.app;
        app.u32[this.u32_offset++] = EVENT_ID[0];
        app.u32[this.u32_offset++] = EVENT_ID[1];
        const skip = this.u32_offset++ - this.u32_ptr;
        this.push_data_u8(bytes);
        if (this.u32_offset & 1) app.u32[this.u32_offset++] = 0;
        const end = (this.u32_offset - this.u32_ptr) >>> 1;
        app.u32[this.u32_ptr + skip] = end;
        app.u32[this.u32_ptr + 1] = end;
    };
}

const videoId = (args) => args.video_id_lo + "_" + args.video_id_hi;

export function createMeetLoader(doc = globalThis.document, win = globalThis.window) {
    const root = doc?.querySelector?.(".canvas_loader") || null;
    const isZh = !win?.navigator?.language || /^zh\b/i.test(win.navigator.language);
    const copy = isZh
        ? {
              appTitle: "HAgency Meeting",
              lobbyTitle: "正在进入会议大厅",
              roomPrefix: "会议号 ",
              loading: "正在加载 WebGL2 实时音视频引擎…",
              init: "正在初始化 GPU 渲染与声学管线…",
              ready: "已就绪",
              noWebgl2: "当前浏览器未开启 WebGL2，无法启动硬件加速会议界面",
              failed: "引擎加载中断，请检查网络连接后重试",
              retry: "重新加载",
          }
        : {
              appTitle: "HAgency Meeting",
              lobbyTitle: "Entering Meeting Lobby",
              roomPrefix: "Room ",
              loading: "Loading WebGL2 real-time media engine…",
              init: "Initializing GPU renderer & audio pipeline…",
              ready: "Ready",
              noWebgl2: "WebGL2 is disabled or unavailable in this browser",
              failed: "Failed to load meeting engine. Check your connection and retry.",
              retry: "Reload",
          };
    const q = (sel) => root?.querySelector?.(sel) || null;
    const titleEl = q(".meet_loader_title");
    const roomEl = q(".meet_loader_room");
    const stageEl = q(".meet_loader_stage");
    const pctEl = q(".meet_loader_pct");
    const barEl = q(".meet_loader_bar");
    const errEl = q(".meet_loader_error");
    const retryEl = q(".meet_loader_retry");

    const rawCode = (
        win?.location?.pathname?.match(/^\/j\/([^/?#]+)/)?.[1] ||
        new URLSearchParams(win?.location?.search || "").get("code") ||
        ""
    ).replace(/\D/g, "");
    if (titleEl) titleEl.textContent = rawCode.length === 9 ? copy.lobbyTitle : copy.appTitle;
    if (roomEl) {
        if (rawCode.length === 9) {
            roomEl.textContent =
                copy.roomPrefix + `${rawCode.slice(0, 3)}-${rawCode.slice(3, 6)}-${rawCode.slice(6)}`;
            roomEl.hidden = false;
        } else {
            roomEl.hidden = true;
        }
    }
    if (retryEl) {
        retryEl.textContent = copy.retry;
        retryEl.onclick = () => win?.location?.reload?.();
    }

    let progress = 0.06;
    const apply = (value, stageText) => {
        progress = Math.max(progress, Math.min(1, Number(value) || 0));
        const pct = Math.round(progress * 100);
        if (barEl?.style?.setProperty) barEl.style.setProperty("--meet-progress", progress.toFixed(3));
        if (pctEl) pctEl.textContent = pct + "%";
        if (stageText && stageEl) stageEl.textContent = stageText;
    };
    apply(0.06, copy.loading);

    return {
        copy,
        root,
        get progress() {
            return progress;
        },
        setProgress: apply,
        complete() {
            apply(1, copy.ready);
            root?.classList?.add?.("is-ready");
        },
        fail(message) {
            root?.classList?.add?.("has-error");
            if (stageEl) stageEl.textContent = message || copy.failed;
            if (errEl) {
                errEl.textContent = message || copy.failed;
                errEl.hidden = false;
            }
            if (retryEl) retryEl.hidden = false;
        },
    };
}

let activeMeetLoader = null;

export class MeetWasmWebGL extends WasmWebGL {
    static async boot({ wasmUrl, wasmBytes = 0, options = {}, env = globalThis } = {}) {
        const doc = env.document;
        const loader = (activeMeetLoader = createMeetLoader(doc, env));
        const canvas = doc?.querySelector?.(".full_canvas");
        const probe = doc?.createElement?.("canvas");
        if (probe?.getContext && !probe.getContext("webgl2")) {
            loader.fail(loader.copy.noWebgl2);
            throw new Error("WebGL2 unavailable");
        }
        try {
            let wasm = null;
            const hasSplit = Boolean(options?.split_data_url || options?.secondary_wasm_url);
            if (!hasSplit && typeof env.fetch === "function" && typeof ReadableStream === "function") {
                const resp = await env.fetch(wasmUrl);
                if (!resp.ok) throw new Error(`HTTP ${resp.status}`);
                const expected =
                    Number(wasmBytes) > 0
                        ? Number(wasmBytes)
                        : Number(resp.headers?.get?.("content-length")) || 13_265_000;
                const limitsPromise =
                    typeof this.read_wasm_memory_limits_from_response === "function" && resp.clone
                        ? this.read_wasm_memory_limits_from_response(resp.clone())
                        : Promise.resolve(null);
                if (resp.body?.getReader) {
                    const reader = resp.body.getReader();
                    let loaded = 0;
                    let lastPct = -1;
                    const tracked = new ReadableStream({
                        async pull(controller) {
                            const { done, value } = await reader.read();
                            if (done) {
                                controller.close();
                                return;
                            }
                            loaded += value.byteLength;
                            const ratio = Math.min(1, loaded / expected);
                            const pct = Math.floor(ratio * 100);
                            if (pct !== lastPct) {
                                lastPct = pct;
                                loader.setProgress(0.08 + ratio * 0.78, loader.copy.loading);
                            }
                            controller.enqueue(value);
                        },
                        cancel(reason) {
                            return reader.cancel(reason);
                        },
                    });
                    let module;
                    if (typeof WebAssembly.compileStreaming === "function") {
                        try {
                            module = await WebAssembly.compileStreaming(
                                new Response(tracked, {
                                    status: 200,
                                    headers: { "Content-Type": "application/wasm" },
                                }),
                            );
                        } catch {
                            wasm = await this.fetch_and_instantiate_wasm(wasmUrl, undefined, options);
                        }
                    } else {
                        const buf = await new Response(tracked).arrayBuffer();
                        loader.setProgress(0.88, loader.copy.init);
                        module = await WebAssembly.compile(new Uint8Array(buf));
                    }
                    if (!wasm && module) {
                        loader.setProgress(0.92, loader.copy.init);
                        const limits = await limitsPromise;
                        wasm = await this.instantiate_wasm(
                            module,
                            undefined,
                            { _post_signal: () => {} },
                            limits,
                        );
                    }
                }
            }
            if (!wasm) {
                loader.setProgress(0.35, loader.copy.loading);
                wasm = await this.fetch_and_instantiate_wasm(wasmUrl, undefined, options);
            }
            if (!wasm || wasm instanceof Error) throw wasm || new Error("Unable to load Hagency Meeting");
            loader.setProgress(0.97, loader.copy.init);
            const app = { loader };
            app.webgl = new this(wasm, app, canvas);
            app.webgl.meetLoader = loader;
            return app;
        } catch (err) {
            loader.fail(loader.copy.failed);
            throw err;
        }
    }

    remove_canvas_loader() {
        if (this._meetLoaderClosing) return;
        this._meetLoaderClosing = true;
        (this.meetLoader || activeMeetLoader)?.complete?.();
        const doc = globalThis.document;
        const loaders = doc?.getElementsByClassName?.("canvas_loader");
        if (!loaders || !loaders.length || typeof globalThis.setTimeout !== "function") {
            super.remove_canvas_loader?.();
            return;
        }
        for (const el of loaders) el.classList?.add?.("is-ready");
        globalThis.setTimeout(() => super.remove_canvas_loader?.(), 170);
    }
    async load_deps() {
        await super.load_deps();
        // A password field exposes bullets to the accessibility tree. Rapid
        // consecutive digits otherwise diff against stale UTF-8 bullet offsets
        // until the next paint. Feed inserts directly to the focused widget.
        this.a11y?.layer.addEventListener("beforeinput", event => {
            if (!event.cancelable || event.isComposing || event.target.type !== "password" ||
                event.inputType !== "insertText" || !event.data ||
                this.a11y.elements.get(this.a11y.focus) !== event.target) return;
            event.preventDefault();
            this.to_wasm.ToWasmTextInput({ input: event.data, replace_last: false, was_paste: false });
            this.do_wasm_pump();
        });
    }

    create_js_message_bridge(wasm_app) {
        super.create_js_message_bridge(wasm_app);
        registerMeetMessages(this.msg_class);
        // Called inside the parent constructor, before subclass field initializers.
        this.rtcPlayers = new Map();
        this.rtcRegistry = new Map();
        this.transport = new MeetTransport(
            window,
            (event) => this.postMeetEvent(event),
            (key, stream) => this.setRTCStream(key, stream),
            () => this.resetRTCVideo(),
        );
    }

    FromWasmMeetCommand(command) {
        // Never defer the command: display capture needs the original user gesture.
        if (command.cmd === "picture_in_picture" && command.session_gen === this.transport.sessionGen) {
            const players = [...this.rtcPlayers.values()].filter(p => p.video.readyState >= 2);
            const player = players.find(p => p.key.endsWith("-screen")) ||
                players.find(p => p.key !== "local") || players[0];
            if (document.pictureInPictureElement) document.exitPictureInPicture().catch(() => {});
            else if (player && document.pictureInPictureEnabled)
                player.video.requestPictureInPicture().catch(() => this.transport.toast("无法打开画中画"));
            else this.transport.toast("暂无可用的画中画视频");
            return;
        }
        this.transport.command(command);
    }

    postMeetEvent(event) {
        this.to_wasm.ToWasmMeetEvent(encoder.encode(JSON.stringify(event)));
        this.scheduleMeetPump();
    }

    scheduleMeetPump() {
        if (this.meetPumpPending) return;
        this.meetPumpPending = true;
        queueMicrotask(() => {
            this.meetPumpPending = false;
            if (this.to_wasm && this.memory) this.do_wasm_pump();
        });
    }

    setRTCStream(key, stream) {
        if (stream) this.rtcRegistry.set(key, stream);
        else this.rtcRegistry.delete(key);
        for (const player of this.rtcPlayers.values()) {
            if (player.key === key) this.attachRTC(player, stream);
        }
    }

    FromWasmPrepareVideoPlayback(args) {
        const source = args.source_url ?? args.source;
        const id = videoId(args);
        const prior = this.rtcPlayers.get(id);
        if (prior) {
            this.detachRTC(prior);
            this.rtcPlayers.delete(id);
        }
        if (typeof source !== "string" || !source.startsWith("rtc:")) {
            return super.FromWasmPrepareVideoPlayback(args);
        }
        const previous = this.video_players?.[id];
        if (previous) {
            this.dispose_video_player(previous);
            delete this.video_players[id];
        }
        const video = document.createElement("video");
        video.muted = video.playsInline = video.autoplay = true;
        const player = {
            video,
            key: source.slice(4),
            texture_id: args.texture_id,
            ids: { video_id_lo: args.video_id_lo, video_id_hi: args.video_id_hi },
        };
        this.rtcPlayers.set(id, player);
        this.attachRTC(player, this.rtcRegistry.get(player.key));
    }

    detachRTC(player) {
        const video = player.video;
        player.onFrame = null;
        if (player.callback != null) video.cancelVideoFrameCallback?.(player.callback);
        video.onloadeddata = video.ontimeupdate = null;
        video.pause();
        video.srcObject = null;
        player.needs_upload = false;
        player.callback = player.frameCount = null;
        const texture = player.texture;
        if (texture && this.textures[player.texture_id] === texture) {
            this.invalidate_texture_dependencies(texture);
            this.gl.deleteTexture(texture);
            delete this.textures[player.texture_id];
        }
        player.texture = null;
    }

    attachRTC(player, stream) {
        this.detachRTC(player);
        if (!stream) return;
        const video = player.video;
        video.srcObject = stream;
        const ready = (player.onFrame = () => {
            if (player.onFrame !== ready) return;
            player.needs_upload = true;
            this.ensure_video_animation_frame();
            if (video.requestVideoFrameCallback) player.callback = video.requestVideoFrameCallback(ready);
        });
        if (video.requestVideoFrameCallback) player.callback = video.requestVideoFrameCallback(ready);
        else if (video.getVideoPlaybackQuality || "webkitDecodedFrameCount" in video) {
            this.ensure_video_animation_frame();
        } else video.onloadeddata = video.ontimeupdate = ready;
        video.play().catch(() => {});
    }

    resetRTCVideo() {
        for (const p of this.rtcPlayers.values()) this.detachRTC(p);
        this.rtcPlayers.clear();
        this.rtcRegistry.clear();
    }

    FromWasmCleanupVideoPlaybackResources(args) {
        const id = videoId(args);
        const p = this.rtcPlayers.get(id);
        if (!p) return super.FromWasmCleanupVideoPlaybackResources(args);
        this.detachRTC(p);
        this.rtcPlayers.delete(id);
        this.to_wasm.ToWasmVideoPlaybackResourcesReleased(p.ids);
        this.scheduleMeetPump();
    }

    FromWasmEndVideoPlayback(args) {
        if (this.rtcPlayers.has(videoId(args))) return this.FromWasmCleanupVideoPlaybackResources(args);
        return super.FromWasmEndVideoPlayback?.(args);
    }

    handle_webgl_context_restored() {
        super.handle_webgl_context_restored();
        for (const p of this.rtcPlayers.values()) {
            p.texture = null;
            if (p.video.srcObject) p.needs_upload = true;
        }
        if (this.rtcPlayers.size) this.ensure_video_animation_frame();
    }

    update_video_textures() {
        if (this.webgl_context_lost) return;
        super.update_video_textures();
        for (const p of this.rtcPlayers.values()) {
            const video = p.video;
            if (!video.srcObject) continue;
            if (!video.requestVideoFrameCallback && !video.ontimeupdate) {
                const count =
                    video.getVideoPlaybackQuality?.().totalVideoFrames ?? video.webkitDecodedFrameCount;
                p.needs_upload ||= count !== p.frameCount;
                p.frameCount = count;
                this.ensure_video_animation_frame();
            }
            if (!p.needs_upload || video.readyState < 2 || !video.videoWidth || !video.videoHeight) continue;
            p.needs_upload = false;
            this.uploadRTC(p);
        }
    }

    uploadRTC(p) {
        const { gl } = this;
        const { video, texture_id } = p;
        const { videoWidth: width, videoHeight: height } = video;
        const limit = this.webgl_limits?.max_texture_size || gl.getParameter(gl.MAX_TEXTURE_SIZE);
        if (!Number.isSafeInteger(texture_id) || texture_id < 0 || width > limit || height > limit) return;
        const old = this.textures[texture_id];
        if (old?._texture_target != null && old._texture_target !== gl.TEXTURE_2D) return;
        const texture = old || gl.createTexture();
        if (!texture) return;
        const resize =
            p.texture !== texture ||
            texture._texture_upload_width !== width ||
            texture._texture_upload_height !== height ||
            texture._render_target_valid === false;
        const active = gl.getParameter(gl.ACTIVE_TEXTURE);
        const bound = gl.getParameter(gl.TEXTURE_BINDING_2D);
        const unpack = gl.getParameter(gl.PIXEL_UNPACK_BUFFER_BINDING);
        const flip = gl.getParameter(gl.UNPACK_FLIP_Y_WEBGL);
        const premul = gl.getParameter(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL);
        const conversion = gl.getParameter(gl.UNPACK_COLORSPACE_CONVERSION_WEBGL);
        try {
            gl.bindBuffer(gl.PIXEL_UNPACK_BUFFER, null);
            gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
            gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
            gl.pixelStorei(gl.UNPACK_COLORSPACE_CONVERSION_WEBGL, gl.BROWSER_DEFAULT_WEBGL);
            gl.bindTexture(gl.TEXTURE_2D, texture);
            if (resize) {
                if (old) this.invalidate_texture_dependencies(old);
                this.configure_texture_parameters(gl, gl.TEXTURE_2D, false, false);
                gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, video);
                this.defer_allocation_check(() => this.invalidate_texture_dependencies(texture));
                this.clear_render_target_allocation(texture);
            } else {
                gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, gl.RGBA, gl.UNSIGNED_BYTE, video);
            }
        } catch (error) {
            if (!old) gl.deleteTexture(texture);
            this.reject_texture_upload({ texture_id, width, height }, "video-texture-upload", String(error));
            return;
        } finally {
            gl.activeTexture(active);
            gl.bindTexture(gl.TEXTURE_2D, bound);
            gl.bindBuffer(gl.PIXEL_UNPACK_BUFFER, unpack);
            gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, flip);
            gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, premul);
            gl.pixelStorei(gl.UNPACK_COLORSPACE_CONVERSION_WEBGL, conversion);
        }
        if (resize) {
            Object.assign(texture, {
                _texture_target: gl.TEXTURE_2D,
                _texture_upload_width: width,
                _texture_upload_height: height,
                _texture_upload_format: "video-rgba8",
                _render_target_valid: true,
            });
            p.texture = this.textures[texture_id] = texture;
            this._invalid_texture_upload_ids?.delete(texture_id);
            this.to_wasm.ToWasmVideoPlaybackPrepared({
                ...p.ids,
                video_width: width,
                video_height: height,
                duration_lo: 0,
                duration_hi: 0,
            });
            this.transport.emit("video_dimensions", { stream_key: p.key, width, height });
        }
        const ms = Math.round(video.currentTime * 1000);
        this.to_wasm.ToWasmVideoTextureUpdated({
            ...p.ids,
            current_position_lo: ms >>> 0,
            current_position_hi: Math.floor(ms / 4294967296),
        });
        this.scheduleMeetPump();
    }
}
