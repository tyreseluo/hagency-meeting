# HAgency Meeting (`hagency-meeting`)

[English](README.md) | **简体中文** · [HVox 实时媒体与语音引擎](https://github.com/tyreseluo/hvox) · [部署指南](deploy/README.md)

100% 纯 Rust 跨平台实时音视频会议系统，包含多区域双活级联 WebRTC SFU 服务端、Makepad WebGL2 Wasm 网页客户端（`https://meeting.hagency.org`）以及 6 端原生 Makepad 客户端技术栈（`macOS`、`Windows`、`Linux`、`iOS`、`Android`、`OpenHarmony / HarmonyOS NEXT`），底层实时媒体转发、弱网抗损与全双工 AI 语音运行时基于 **[HVox](https://github.com/tyreseluo/hvox)**（`hvox-proto`、`hvox-core`、`hvox-transport`、`hvox-agent`、`hvox-client`）构建。

---

## 底层实时媒体与语音底座（[HVox](https://github.com/tyreseluo/hvox)）

`hagency-meeting` 的媒体路由内核、客户端弱网韧性与随行 AI 语音智能体直接构建在 **[HVox](https://github.com/tyreseluo/hvox)** Crate 体系之上：

- **`hvox-core` + `hvox-transport`**（接入 `hagency-meet-sfu`）：稳态零堆分配分代数据包路由器（`DenseSlab` + 连续 `ForwardEdge` 切片）、按房间分片的单端口 UDP 复用（`7882/udp`）、被动 ICE-TCP（`7881/tcp`）、内置 STUN/TURN（`3478/udp`）、Provisional DTLS 首飞暂存、事务级边缘 GOP 环形缓存、显式 RFC 2198 Opus RED、`Public | Whisper | EarPiece` 密码学三平面语音隔离，以及独立的 `ScreenAudio` 屏幕共享伴音公开转发。
- **`hvox-client`**（接入 `hagency-rtc`）：32 槽零分配环形 `JitterBuffer`、自适应 RFC 2198 Opus RED 上行冗余、二阶段 HMAC 授权 `WhisperUplinkController`（`150 ms` / `7,200 samples @ 48 kHz` 采集时钟防漏音尾音门限）与 RFC 6184 H.264 RTP 分片重组。
- **`hvox-agent`**（接入 `hagency-meet-agent`）：进程内 128 字节对齐无等待原子 SPSC `AudioBus`、作用域隔离 `300 ms` `PreRollRing`、媒体 PTS VAD + `TurnDetector`、O(1) 备用队列交换瞬时打断（`125 ns` Barge-In）、`20 ms` 绝对时钟 `PacedAudioInjector`，以及 SHA-256 `ActionGate` 人机回环任务审批状态机。

---

## Workspace Crates

- **`crates/hagency-meet-proto`**：共享协议契约——9 位会议号（`100-000-000`..`899-999-999`，含 Luhn 校验位）与 `9XX-XXX-XXX` 个人固定会议号（PMI）、6 位数字入会密码与 `?pwd=` HMAC 签名、默认密码直入访客策略、区域边缘目录（`/api/v1/regions`）、REST 与 WebSocket 信令 DTO、中英双语剪贴板邀请生成/解析器，以及 Matrix `org.hagency.meeting.{invite,state,task}` 事件定义。
- **`crates/hagency-meet-sfu`**：基于 **HVox**（`hvox-core` + `hvox-transport` + `hvox-proto`）的 WebRTC SFU 媒体引擎——按房间分片 UDP Mux（`7882/udp`）、ICE-TCP 回退（`7881/tcp`）、内置轻量 STUN/TURN（`3478/udp`）、Simulcast/Dynacast 分层选路、边缘 GOP 缓存与 PLI/FIR 关键帧桥接、跨区域无环 SFU 媒体级联（麦克风 Opus + 独立屏幕共享伴音 Opus + 摄像头/桌面共享 H.264）及按发言人作用域隔离的音频旁路采样。
- **`crates/hagency-meet-server`**：单二进制纯 Rust 会议服务端（`tokio` + `axum` + `rusqlite` WAL + `hagency-meet-sfu`）——多区域双活控制面与 SFU 媒体级联网格（`成都 ⇄ 美西`）、预压缩 Brotli/Gzip `/wasm/*` 静态资源分发、Matrix OpenID 身份核验、MatrixRTC `/matrix-rtc/sfu/get` 兼容接口，以及 macOS / Linux 生产部署清单（`deploy/`）。
- **`crates/hagency-meet-ui`**：跨 6 大原生平台 + WebGL2 的自适应 Makepad UI 组件库（`script_mod!` DSL）——桌面双栏 `MeetingHubView`、`PreJoinLobbyView`、带私密授意 `Whisper` 状态条与 AI 参谋抽屉的 `MeetingStageView`、支持微信/iOS 竖屏锁死 90° 画布旋转横屏全屏与视频边界限幅双指缩放的移动端紧凑舞台，以及可拖拽贴边吸附 `InAppPiPOverlay`。
- **`crates/hagency-meet-wasm`**：纯 Makepad WebGL2 Wasm 网页会议应用（`https://meeting.hagency.org/j/{code}`），与原生客户端复用同一套 `hagency-meet-ui` 组件，并直接绑定零拷贝外部 WebRTC GPU 视频纹理。
- **`crates/hagency-meet-web`**：浏览器 WebGL2/WebRTC 宿主桥接层（`MeetWasmWebGL` + `MeetTransport`）——多区域并发 RTT 测速就近选路与故障回退、`.wasm` 与子集化中文字体并行流式预加载、独立第 4 路屏幕共享系统/标签页伴音收发、同步用户手势媒体激活与移动端视口双指缩放防冲突锁死。
- **`crates/hagency-rtc`**：基于 **HVox**（`hvox-client` + `hvox-proto`）的跨平台客户端 WebRTC 会话层——统一入口 `/api/v1/regions` 自动测速寻址、自适应抖动缓冲 / Opus RED / PLC / `150 ms` 尾门控私密授意上行、H.264 RTP 封包与重组、独立屏幕共享系统伴音混音、纯 Rust G.722/G.711 + 原生 Opus，以及桌面硬件媒体后端（`macOS`、`Windows`、`Linux`）。
- **`crates/hagency-rtc-mobile`**：移动端与鸿蒙硬件媒体后端（`iOS` VideoToolbox/ReplayKit/AVAudioSession、`Android` AMediaCodec/Camera2/MediaProjection/AAudio、`OpenHarmony` OH_AVCodec/OH_Camera/OH_AVScreenCapture/OHAudio + NAPI 桥接及 `webpki-root-certs` TLS 辅助库）。
- **`crates/hagency-meet-agent`**：静默旁听会议参谋、私密耳返/按需建议、基于 **HVox**（`hvox-agent` + `hvox-proto`）的进程内零拷贝全双工随行语音运行时，以及经 `ActionGate` 密码学人类审批确认的 Matrix / Webhook 任务派发器。
