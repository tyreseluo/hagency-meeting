(() => {
'use strict';

const {document,navigator,Math,Date,clearTimeout,setTimeout,clearInterval,setInterval}=window;
const {min,max,round,floor}=Math;
const now=()=>Date.now();
const toggle=(node,key,on)=>node?.classList.toggle(key,on);
const $ = id => document.getElementById(id);
const query = selector => document.querySelector(selector);
function el(tag, text, cls) {
  const n = document.createElement(tag);
  n.textContent = text || '';
  if (cls) n.className = cls;
  return n;
}
const nickname=$('name'),
  clockNode=$('clock'),
  searchBox=$('search'),
  langButton=$('lang'),
  composer=$('message'),
  historyBox=$('messages'),
  chatButton=$('chat'),
  listen=$('listen'),
  toastBox=$('toast'),
  codeInput=$('code'),
  recordButton=$('record');
const paths = {
  lock:'M5 10h14v11H5zM8 10V7a4 4 0 0 1 8 0v3M12 14v3',
  video:'M15 10l6-4v12l-6-4zM2 5h13v14H2z',
  mic:'M9 5a3 3 0 0 1 6 0v7a3 3 0 0 1-6 0z M5 10v2a7 7 0 0 0 14 0v-2 M12 19v3',
  flip:'M2 6h5l2-3h6l2 3h5v15H2z M8 12a4 4 0 1 1 1 4M8 9v3h3',
  share:'M8 17H2V3h20v14h-6 M12 21V9m-4 4 4-4 4 4',
  people:'M5 8a4 4 0 1 0 8 0 4 4 0 1 0-8 0 M2 21c0-9 14-9 14 0M17 4q6 4 0 8m2 4q3 1 3 5',
  chat:'M6 19l-3 3V3h18v16zM8 9h8M8 13h5',
  hand:'M6 13V6q2-4 4 0v5-7q2-4 4 0v7-5q2-4 4 0v6-3q2-4 4 0v6c0 8-11 10-15 4l-5-7q-1-4 3-1z',
  copy:'M9 9h13v13H9zM5 15H2V2h13v3',
  external:'M15 3h6v6M21 3 10 14M10 4H3v17h17v-7',
  shield:'M12 2q4 3 8 3v7q0 6-8 10-8-4-8-10V5q4 0 8-3z M9 12l2 2 4-5',
  leave:'M2 2l20 20M3 3q-2 1-1 4a21 21 0 0 0 15 15q3 1 4-1M8 8l-1 2q2 5 7 7l2-1M16 14l6 1v3M6 2h3l1 4',
  grid:'M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z',
  speaker:'M2 4h14v16H2zM20 5h2M20 12h2M20 19h2',
  send:'M3 3l19 9-19 9 3-9zM6 12h16',
  record:'M2 12a10 10 0 1 0 20 0 10 10 0 1 0-20 0M9 12a3 3 0 1 0 6 0 3 3 0 1 0-6 0',
  stop:'M5 5h14v14H5z',
  close:'M6 6l12 12M6 18 18 6'
};
function storage(key,value) {
  try {
    if (value === undefined) return localStorage.getItem('meet.'+key);
    localStorage.setItem('meet.'+key,value);
  } catch {} // Private browsing can disable storage.
}
let zh = /^zh/i.test(storage('lang') || navigator.language);
const t = pair => pair.split('|')[+zh] || pair;
function icon(node, key, pair, off=false) {
  // Only constant paths are inserted as markup. User and server text use textContent.
  node.innerHTML = '<svg aria-hidden=true viewBox="0 0 24 24" fill=none stroke=currentColor stroke-width=1.8 width=20 height=20 stroke-linecap=round stroke-linejoin=round><path d="'+paths[key]+(off?'M2 2l20 20':'')+'"/></svg>';
  if (pair) {
    node.append(el('span',t(pair)));
    node.setAttribute('aria-label',node.title=t(pair));
  }
  toggle(node,'off',off);
}
function translate() {
  document.documentElement.lang = zh ? 'zh-CN' : 'en';
  shareQuality.setAttribute('aria-label',t('Share quality|共享清晰度'));
  langButton.textContent = zh ? 'EN' : '中文';
  for (const n of document.querySelectorAll('[data-t],[data-i]')) {
    if (n.dataset.i) icon(n,n.dataset.i,n.dataset.t);
    else n.textContent = t(n.dataset.t);
  }
  for (const [field,label] of [[hostPin,'Host PIN|主持人密码'],[searchBox,'Search members|搜索参会成员'],[composer,'Message all|发送给所有人']])
    field.setAttribute('aria-label',field.placeholder=t(label));
  historyBox.dataset.empty=t('No messages yet|暂无聊天消息');
  for (const k of kinds) {
    $(k).setAttribute('aria-label',t(labels[k]));
  }
  if (page === 'lobby') { showInfo(); devices(); }
  if (page === 'entry') formatCode();
  if (page === 'notice') notice(reason);
  if (page === 'stage') { controls(); render(); }
}
langButton.onclick = () => {
  zh = !zh;
  storage('lang',zh?'zh':'en');
  translate();
};
let toastTimer, page, reason;
function toast(pair,prefix='') {
  toastBox.textContent = prefix+t(pair);
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => toastBox.textContent='',4000);
}
function show(id) {
  page = id;
  if (id!=='lobby') attach(previewVideo,null);
  for (const n of query('main').children) n.hidden = n.id !== id;
  const live = id === 'stage';
  toggle(document.body,'live',live);
  const brand = $('brand');
  (id==='lobby'?$('join'):$(id)).prepend(brand);
  brand.hidden = live;
  (live?query('header'):brand).append(langButton);
  query('nav').hidden = query('header').hidden = !live;
  window.scrollTo(0,0);
}
const parsed = new URL(location.href);
const hash = new URLSearchParams(location.hash.slice(1));
const raw = location.pathname.match(/^\/j\/([^/]+)\/?$/)?.[1] ||
  parsed.searchParams.get('code') || hash.get('roomId') || '';
const code = raw.replace(/[- ]/g,'');
const params=parsed.searchParams, flag=k=>params.get(k)==='1';
if (params.has('pwd') || hash.has('pwd')) {
  params.delete('pwd');
  if (hash.has('pwd')) {
    hash.delete('pwd');
    parsed.hash=hash.toString() ? '?'+hash : '';
  }
  history.replaceState(null,'',parsed);
}
const key='hm_s_'+code;
// Only public media preferences survive a reload. Whisper never resumes with an open mic.
let saved, sessionTicket, agents=[], enteredPasscode;
try {
  saved=JSON.parse(sessionStorage.getItem(key));
  if (!saved?.n || !saved.t) saved=null;
} catch {}
function remember() {
  if (!sessionTicket) return;
  try {
    sessionStorage.setItem(key,JSON.stringify({t:sessionTicket,n:nickname.value.trim(),
      m:micEnabled(),v:!!local.video,a:agents}));
  } catch {}
}
function clearSession() {
  sessionTicket=null;
  try { sessionStorage.removeItem(key); } catch {}
}
const pin=$('pin'), previewVideo=query('#preview video');
const format = n => n.replace(/(\d{3})(?=\d)/g,'$1-');
function luhn(n) {
  if (n.length!==9 || n[0]==='0') return false;
  let sum = 0;
  for (let i=0;i<9;i++) {
    const v = +n[i] * (i%2 ? 2 : 1);
    sum += v>9 ? v-9 : v;
  }
  return sum%10 === 0;
}
function formatCode() {
  const input = codeInput;
  const before = input.value.slice(0,input.selectionStart).replace(/\D/g,'');
  const digits = input.value.replace(/\D/g,'').slice(0,9);
  input.value = format(digits);
  const pos = format(before).length;
  input.setSelectionRange(pos,pos);
  const valid = luhn(digits);
  $('next').disabled = !valid;
  toggle($('hint'),'bad',!valid);
  $('hint').textContent = digits.length<9 ? '' :
    t(valid?'✓ Valid|✓ 有效':'Check the meeting ID|请核对会议号');
}
codeInput.oninput = formatCode;
$('entry').onsubmit = e => {
  e.preventDefault();
  const n = codeInput.value.replace(/-/g,'');
  if (luhn(n)) location.assign('/j/'+n+($('sim').checked?'?simcam=1':''));
};

// Only the public origin supplies the routing table. Never navigate to a probe.
function webBase(value,publicOnly=false) {
  if (typeof value!=='string') return '';
  try {
    const url=new URL(value);
    if (url.protocol!=='https:' && !(url.protocol==='http:' && location.protocol==='http:')) return '';
    if (url.username || url.password || url.search || url.hash) return '';
    if (publicOnly && (/^[\d.]+$/.test(url.hostname) || url.hostname.startsWith('['))) return '';
    return url.href.replace(/\/+$/,'');
  } catch { return ''; }
}
async function discoverRegions() {
  const config=await fetchMeeting('/api/v1/regions',2500);
  canonicalBase=webBase(config.canonical_base_url,true);
  const edges=[...new Set(config.edges.map(edge=>webBase(edge?.api_base_url)).filter(Boolean))];
  if (edges.length<2) return edges;
  const probes=await Promise.all(edges.map(async base=>{
    const start=performance.now();
    try {
      if (await fetchMeeting(base+'/healthz',2500,null,true)) {
        return {base,rtt:performance.now()-start};
      }
    } catch {} // A failed probe excludes only this candidate.
  }));
  return probes.filter(Boolean).sort((a,b)=>a.rtt-b.rtt).map(p=>p.base);
}
let canonicalBase='', activeEdgeBase='', requestSerial=0;
const regionReady=discoverRegions().catch(()=>[]).then(edges=>{
  const candidates=edges.map(base=>base===location.origin?'':base);
  activeEdgeBase=candidates[0] || '';
  return candidates;
});
const endpoint = '/api/v1/meetings/'+code+'/';
const network = 'Disconnected|连接中断';
const locked = 'Meeting locked|会议已锁定';
const ended = 'Meeting ended|会议已结束';
const wait = 'Waiting for host|等待准入';
const previewUnavailable='Preview failed|预览失败';
let meeting, blocked, error='', previewError='', offline=false, joining=false, checking=false;
function showInfo() {
  $('number').textContent = $('room').textContent = format(code);
  $('deep').href = 'hagency://meet/'+code;
  $('title').textContent = meeting?.title || 'Hagency Meeting';
  $('meta').textContent = !meeting && checking?t('Loading…|加载中…'):'';
  const live = meeting?.status==='live';
  toggle($('state'),'online',live);
  $('state').textContent = live ? meeting.participant_count+t(' in meeting| 人正在会中') :
    meeting?.status==='scheduled'?t('Upcoming|待开始'):'';
  pin.disabled=meeting?.has_passcode===false;
  $('password').hidden=pin.disabled || !!saved;
  blocked = meeting?.status==='ended' ? ended : meeting?.locked ? locked : '';
  $('error').textContent = t(blocked || error || previewError);
  $('refresh').hidden = !offline;
  $('refresh').disabled = checking || joining;
  toggle($('enter'),'busy',joining || !!saved);
  $('enter').disabled = !!blocked || joining || !!saved;
  $('enter').textContent = t(saved?'Rejoining…|正在恢复入会…':joining?'Joining…|正在加入…':'Join Meeting|加入会议');
}
async function fetchMeeting(url,timeout,body,probe=false) {
  const controller = new AbortController();
  const timer = setTimeout(()=>controller.abort(),timeout);
  try {
    const result = await fetch(url,{
      signal:controller.signal, cache:'no-store', redirect:'error',
      ...(body && {method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body)})
    });
    if (probe) return result.ok;
    const data = await result.json().catch(e=>{
      if (result.ok && !(e instanceof SyntaxError)) throw e;
      return null;
    });
    if (!result.ok || !data) throw {status:result.status, info:JSON.stringify(data)};
    return data;
  } finally { clearTimeout(timer); }
}
async function request(route,body) {
  const serial=++requestSerial;
  const edges=await regionReady;
  let failure;
  for (const base of new Set([activeEdgeBase,...edges,''])) {
    try {
      const data=await fetchMeeting(base+endpoint+route,15000,body);
      // A slow lobby refresh must not move a newer join to a different SFU.
      if (serial===requestSerial) activeEdgeBase=base;
      return data;
    } catch (e) {
      // Authentication, rate limits and other server decisions are final.
      if (e.status && e.status!==404) throw e;
      failure=e;
    }
  }
  throw failure;
}
async function refresh(auto=false) {
  if (checking || joining) return;
  checking = true;
  if (!auto) {
    if (error!==locked) error='';
    showInfo();
  }
  try {
    const info = await request('preview');
    if (page==='lobby') {
      meeting = info;
      previewError='';
      offline=false;
      if (error===locked && !meeting.locked) error = '';
      if (saved && meeting.status!=='ended') return join(saved);
    }
  } catch (e) {
    if (page==='lobby') {
      offline=!e.status;
      previewError=e.status===404?'Meeting not found|未找到会议':previewUnavailable;
    }
  }
  saved=null;
  checking = false;
  if (page==='lobby') showInfo();
}
function lobby() {
  started=null;
  show('lobby');
  if (!saved && sim.checked && !local.video) getDevice('video');
  devices();
  refresh();
}
$('refresh').onclick = () => refresh();
setInterval(()=>{ if (page==='lobby' && !document.hidden) refresh(true); },10000);
$('join').onsubmit=e=>{
  e.preventDefault();
  if (!joining && !blocked && !saved) join();
};
async function join(previous) {
  checking=false;
  const name=previous?.n||nickname.value.trim();
  nickname.value=name;
  if (!name) {
    error = 'Enter your name|请输入昵称';
    showInfo();
    return nickname.focus();
  }
  if (!previous && !pin.disabled && !pin.validity.valid) {
    error='Enter the 6-digit passcode|请输入 6 位入会密码';
    showInfo();
    return pin.focus();
  }
  const passcode=(previous||pin.disabled)?undefined:pin.value;
  resume();
  storage('name',name);
  joining = true;
  error = '';
  showInfo();
  try {
    const result=previous?
      await request('guest-join',{display_name:name,resume_ticket:previous.t}):
      await request('join-guest',{display_name:name,passcode});
    if (page !== 'lobby') return;
    if (result.state !== 'joined' && result.state !== 'waiting') throw result;
    // An unanswered permission prompt must never enable a device after joining.
    for (const k of kinds) if (!local[k]) stop(k);
    enteredPasscode=passcode || result.meeting?.passcode;
    pin.value='';
    if (previous) agents=previous.a||[];
    connect(result);
    if (previous?.m) getDevice('audio');
    if (previous?.v) getDevice('video');
  } catch (e) {
    if (previous && [401,403,404].includes(e.status)) return clearSession();
    error=e.status===429?'Try later|稍后再试':e.status===404?'Meeting not found|未找到会议':
      /not_started/i.test(e.info)?'Not started|未开始':/locked/i.test(e.info)?locked:/ended/i.test(e.info)?ended:/full/i.test(e.info)?'Room full|会议已满':
      /banned/i.test(e.info)?'Rejoin disabled|禁止再次入会':network;
    if (error===network && [400,401,403,422].includes(e.status)) {
      error='Check name and PIN|核对昵称和密码';
      pin.value='';
      pin.focus();
    }
  } finally {
    saved=null;
    joining = false;
    if (page==='lobby') showInfo();
  }
};
function notice(pair) {
  reason = pair;
  show('notice');
  icon(query('#notice .symbol'),pair===wait?'people':'leave');
  toggle($('notice'),'waiting',pair===wait);
  $('status').textContent = t(pair);
  $('subject').textContent = [meeting?.title,format(code),started && clockNode.textContent].filter(Boolean).join(' · ');
  $('back').textContent = t(pair===wait?'Cancel|取消等候':'Rejoin|重新加入');
}
$('back').onclick = () => {
  if (reason===wait) finish('Left|已退出');
  else lobby();
};

// Each device has its own acquisition generation, independent permission and fallback.
const kinds = ['audio','video'];
const labels = {audio:'Microphone|麦克风',video:'Camera|摄像头'};
const md = navigator.mediaDevices;
const local = {}, seq = {audio:0,video:0,screen:0}, failed = {};
const micEnabled=()=>!!local.audio?.enabled;
const unavailable = 'Media needs HTTPS|采集需 HTTPS';
const unavailableRTC = 'Media unavailable|音视频不可用';
const screenDenied = 'Sharing disabled|禁止共享';
const retryDevice = 'Check permissions|检查权限';
let ctx, facing='user';
const meters = new Map();
function resume() {
  try {
    ctx ||= new (window.AudioContext || window.webkitAudioContext)();
    ctx.resume().catch(()=>{});
  } catch {}
}
function measure(track) {
  if (!track || meters.has(track)) return;
  resume();
  try {
    const input = ctx.createMediaStreamSource(new MediaStream([track]));
    const analyser = ctx.createAnalyser();
    analyser.fftSize = 512;
    input.connect(analyser);
    if (mix) input.connect(mix);
    const buffer = new Uint8Array(analyser.fftSize);
    meters.set(track,{
      input,
      level() {
        analyser.getByteTimeDomainData(buffer);
        let power = 0;
        for (const v of buffer) power += (v-128)**2;
        return min(1,Math.sqrt(power/buffer.length)/24);
      }
    });
  } catch {}
}
function unmeasure(track) {
  meters.get(track)?.input.disconnect();
  meters.delete(track);
}
const level = track => meters.get(track)?.level() || 0;
function attach(node, track) {
  if ((node.srcObject?.getTracks()[0] || null) === (track || null)) return;
  node.srcObject = track ? new MediaStream([track]) : null;
  if (track) play(node);
}
function play(node) {
  node.play().catch(e=>{
    if (e.name==='NotAllowedError' && page==='stage') listen.hidden = false;
  });
}
listen.onclick = () => {
  resume();
  listen.hidden = true;
  for (const n of document.querySelectorAll('audio,video')) if (n.srcObject) play(n);
};
const PALETTE='356cb0 7556a8 ad4874 257d75 b55a30 b74747 4a6b83 515da8 926b28 677c32 287c97 905587'.split(' ');
function avatar(node,name) {
  let h=2166136261;
  for (const b of new TextEncoder().encode(name.trim())) h=Math.imul(h^b,16777619)>>>0;
  node.style.background="#"+PALETTE[h%12];
  node.textContent=Array.from(name.trim())[0]?.toUpperCase() || 'H';
}
const sim = $('sim');
$('demo').hidden=!flag('demo') && !flag('sim');
sim.checked = flag('simcam');
// The camera, presentation and recording all use a 16:9 canvas.
function surface(width) {
  const c=el('canvas');
  c.width=width;
  c.height=width*9/16;
  return c;
}
function animation(width,fps,draw) {
  const canvas=surface(width);
  const [track]=canvas.captureStream(fps).getTracks();
  const paint=()=>draw(canvas.getContext('2d'),performance.now()/1000);
  paint();
  const timer=setInterval(()=>track.readyState==='ended'?clearInterval(timer):paint(),1000/fps);
  return track;
}
// Share test artwork across the two synthetic streams, including a
// moving progress bar to make dropped frames easy to spot.
function demoFrame(g,t) {
  const w=g.canvas.width;
  g.fillStyle='#101722';
  g.fillRect(0,0,w,w);
  g.fillStyle='#72d3df';
  g.fillRect(0,w*.45,t*100%w,4);
  g.font=w/16+'px system-ui';
  g.fillText(w===320?nickname.value:meeting.title,16,w/6,w-32);
}
// The mix follows the live mic meters as tracks change.
let recorder, mix;
function recordingUI() {
  $('rec').hidden=!recorder && !meeting.recording_active;
  icon(recordButton,recorder?'stop':'record',recorder?'Stop recording|停止录制':'Record|录制');
  toggle(recordButton,'off',!!recorder);
}
function paintMeeting(g) {
  g.fillStyle='#101722';
  g.fillRect(0,0,1280,720);
  g.fillStyle='white';
  g.font='20px system-ui';
  g.fillText(meeting.title,18,32,1080);
  g.fillText(clockNode.textContent,1150,32);
  const focus=query('.focus');
  const count=tiles.size-(focus?1:0);
  const cols=focus?1:Math.ceil(Math.sqrt(count));
  const width=(focus?300:1280)/cols;
  const height=664/Math.ceil(count/cols);
  let i=0;
  for (const tile of tiles.values()) {
    const [avatar,v,label]=tile.children;
    const big=tile===focus;
    const x=big?4:4+(focus?980:0)+i%cols*width;
    const y=big?52:52+floor(i++/cols)*height;
    const w=big?972:width-8,h=big?656:max(1,height-8);
    g.fillStyle='#1b2636';
    g.fillRect(x,y,w,h);
    if (!v.hidden && v.readyState>=2 && v.videoWidth) {
      const scale=min(w/v.videoWidth,h/v.videoHeight);
      const a=v.videoWidth*scale,b=v.videoHeight*scale;
      g.drawImage(v,x+(w-a)/2,y+(h-b)/2,a,b);
    } else {
      g.fillStyle=avatar.style.background;
      g.beginPath();
      g.arc(x+w/2,y+h/2,min(38,h/4),0,7);
      g.fill();
      g.fillStyle='white';
      g.fillText(avatar.textContent,x+w/2-8,y+h/2+6);
    }
    g.fillStyle='#101722cc';
    g.fillRect(x,y+h-32,w,32);
    g.fillStyle='white';
    g.fillText(label.textContent,x+8,y+h-9,w-16);
  }
}
function stopRecording() {
  if (!recorder) return;
  if (recorder.state!=='inactive') recorder.stop();
  recorder=null;
  for (const {input} of meters.values()) input.disconnect(mix);
  mix=null;
  send('set_recording_state',{recording:false});
  recordingUI();
}
recordButton.onclick=()=>{
  if (recorder) return stopRecording();
  if (!self) return;
  let stream;
  try {
    const mimeType=['video/mp4;codecs=avc1','video/webm;codecs=vp9,opus','video/webm;codecs=vp8,opus','video/webm']
      .find(m=>MediaRecorder.isTypeSupported(m));
    stream=new MediaStream([animation(1280,15,paintMeeting)]);
    resume();
    mix=ctx.createMediaStreamDestination();
    // Keep the audio timeline running even if everyone starts muted.
    const silence=ctx.createConstantSource();
    silence.offset.value=0;
    silence.connect(mix);
    stream.addTrack(mix.stream.getAudioTracks()[0]);
    const r=new MediaRecorder(stream,{mimeType});
    const chunks=[];

    r.ondataavailable=e=>{if(e.data.size) chunks.push(e.data)};
    r.onstop=()=>{
      silence.stop();
      for (const track of stream.getTracks()) track.stop();
      if (recorder===r) stopRecording();
      if (!chunks.length) return toast(unavailableRTC);
      const a=el('a');
      a.href=URL.createObjectURL(new Blob(chunks,{type:r.mimeType}));
      a.download='Hagency-Meet-'+code+'-'+now()+(r.mimeType.includes('mp4')?'.mp4':'.webm');
      a.click();
      setTimeout(()=>URL.revokeObjectURL(a.href),60000);
      toast('Recording saved|录像已保存');
    };
    r.start(1000);
    silence.start();
    recorder=r;
    for (const {input} of meters.values()) input.connect(mix);
    send('set_recording_state',{recording:true});
    recordingUI();
  } catch {
    if (recorder) stopRecording();
    else {
      mix=null;
      for (const track of stream?.getTracks()||[]) track.stop();
    }
    toast('Cannot record|无法录制');
  }
};

const coarse=matchMedia('(pointer:coarse)');
const cameras=$('video');
const canFlip=()=>!!local.video && !sim.checked && (cameras.options.length>2 || coarse.matches);
function flipButtons() {
  $('switch').hidden=$('flip').hidden=!canFlip();
}
function preview() {
  const v = previewVideo;
  toggle(v,'mirror',!sim.checked && facing==='user');
  v.hidden = !local.video;
  attach(v,local.video);
  avatar(query('#preview .avatar'),nickname.value);
  for (const k of kinds) {
    const b=$(k+'Off');
    icon(b,k==='audio'?'mic':'video',labels[k],!local[k]);
    b.setAttribute('aria-pressed',!!local[k]);
  }
  const meter=el('i');
  meter.id='meter';
  meter.append(el('i'));
  $('audioOff').append(meter);
  const missing = kinds.filter(k=>failed[k] && (k!=='video'||!sim.checked)).map(k=>t(labels[k]));
  $('devices').hidden = !md?.getUserMedia;
  flipButtons();
  $('deviceInfo').textContent = !md?.getUserMedia?t(unavailable):
    missing.length ? missing.join(' / ')+' · '+t(retryDevice) : '';
}
nickname.oninput = preview;
let scan=0;
async function devices() {
  if (page!=='lobby' && page!=='stage') return;
  if (page==='lobby') preview();
  const serial=++scan;
  const list = await md?.enumerateDevices?.().catch(()=>[]) || [];
  if (serial!==scan) return;
  for (const k of kinds) {
    const select = $(k);
    const selected = local[k]?.getSettings?.().deviceId || select.value;
    select.replaceChildren(new Option(t(labels[k]),''));
    for (const d of list.filter(d=>d.kind===k+'input' && d.deviceId)) {
      select.add(new Option(d.label || t(labels[k])+' '+select.length,d.deviceId));
      if (d.deviceId===selected) select.value = selected;
    }
    select.disabled = select.length===1 || k==='video' && sim.checked;
  }
  flipButtons();
}
function setTrack(k,track) {
  const old = local[k];
  if (k==='screen') {
    if (!track) {
      sharing=false;
      if (modal.open) modal.close();
    }
    $('sharing').hidden=!track;
    ++screenGen;
    resetAdaptation();
    appliedScreen=observedCapture=null;
    desiredTier=shareQuality.value==='auto'?'ultra':shareQuality.value;
    retryCount=retryIn=0;
    $('shareTier').textContent=track?t('Applying…|设置中…'):'';
  }
  if (old) {
    old.onmute = old.onended = null;
    old.stop();
    unmeasure(old);
  }
  local[k] = track;
  if (track) {
    track.onended = () => stop(k);
    if (k==='audio') {
      track.enabled=!privateMode;
      track.onmute=track.onended=health;
      measure(track);
    }
    if (k==='video') facing = track.getSettings?.().facingMode || facing;
  }
  if (page==='lobby') preview();
  if (page==='stage') {
    if (pc) publish(k);
    updateMedia();
  }
}
function health() {
  if (ctx) resume();
  if (local.audio?.readyState==='ended') {
    if (privateMode) stop('audio');
    else getDevice('audio');
  }
}
window.addEventListener('focus',health);
document.addEventListener('visibilitychange',health);
function stop(k) {
  ++seq[k];
  setTrack(k,null);
}
async function getDevice(k, flip=false) {
  if (k==='audio' && privateMode) return;
  if (k==='audio' && me()?.unmute_blocked) return toast(noMic);
  const serial = ++seq[k];
  let id = $(k).value;
  if (flip) {
    // Desktop cameras often lack facingMode. Cycle the actual inputs there.
    if (coarse.matches) {
      facing = facing==='user'?'environment':'user';
      id = cameras.value = '';
    } else {
      const inputs=Array.from(cameras.options).slice(1);
      const current=local.video.getSettings?.().deviceId || id;
      id=cameras.value=inputs[(inputs.findIndex(d=>d.value===current)+1)%inputs.length].value;
    }
  }
  // iOS may require releasing the old camera before opening its other lens.
  if (local[k]) setTrack(k,null);
  if (k==='video' && sim.checked) {
    try {
      setTrack(k,animation(320,15,demoFrame));
    } catch {
      stop(k);
      toast('No demo camera|演示不可用');
    }
    return;
  }
  const audio={echoCancellation:true,noiseSuppression:true,autoGainControl:true};
  const constraints=k==='audio' ? (id?{...audio,deviceId:{ideal:id}}:audio) :
    id?{deviceId:{exact:id}}:{facingMode:{ideal:facing},width:{ideal:1280},height:{ideal:720}};
  try {
    let stream;
    try { stream=await md.getUserMedia({[k]:constraints}); }
    catch(e) {
      if (k!=='audio'||!id||serial!==seq[k]) throw e;
      stream=await md.getUserMedia({audio});
    }
    const [track] = stream.getTracks();
    if (serial!==seq[k]) return track.stop();
    failed[k] = false;
    setTrack(k,track);
  } catch {
    if (serial!==seq[k]) return;
    failed[k] = true;
    setTrack(k,null);
    if (page==='stage') toast(md?.getUserMedia?retryDevice:unavailable);
  }
  devices();
}
for (const k of kinds) {
  $(k).onchange = () => { if (local[k]) getDevice(k); };
  $(k+'Off').onclick = $(k==='audio'?'mic':'cam').onclick = () => {
    if (k==='audio') resume();
    local[k]?stop(k):getDevice(k);
  };
}
sim.onchange=()=>{
  if (sim.checked) getDevice('video');
  else stop('video');
  devices();
};
$('switch').onclick = $('flip').onclick = () => {
  if (canFlip()) getDevice('video',true);
};
// Capture once at high resolution. Sender scaling can change without a
// second permission prompt or replacing the live presentation track.
const shareQuality=$('shareQuality');
const screenTiers={
  ultra:{label:'1440p60',bitrate:12_000_000,fps:60,width:2560,height:1440},
  fhd:{label:'1080p60',bitrate:6_000_000,fps:60,width:1920,height:1080},
  hd:{label:'720p30',bitrate:2_200_000,fps:30,width:1280,height:720}
};
let desiredTier='ultra', appliedScreen, observedCapture, screenGen=0, retuneScreen;
function screenCapture() {
  const track=local.screen;
  const {width=0,height=0}=track.getSettings();
  return {track,width,height};
}
function sameCapture(a,b) {
  return a?.track===b.track && a.width===b.width && a.height===b.height;
}
let retryCount=0, retryIn=0;
let poor=0, strained=0, good=0, excellent=0;
function resetAdaptation() {
  poor=strained=good=excellent=0;
}
function showTier() {
  const badge=$('shareTier');
  if (appliedScreen && sameCapture(appliedScreen,observedCapture)) {
    badge.textContent=screenTiers[appliedScreen.tier].label;
  } else {
    // The capture dimensions describe the input, never a confirmed encode.
    const {width,height}=local.screen?.getSettings?.()||{};
    badge.textContent=width && height?t('Source |采集 ')+width+'×'+height:t('Default|浏览器默认');
  }
}
function setTier(tier) {
  desiredTier=tier;
  retryCount=retryIn=0;
  if (local.screen) retuneScreen?.();
}
shareQuality.onchange=()=>{
  resetAdaptation();
  // Re-enter automatic mode at the last confirmed rate.
  setTier(shareQuality.value==='auto'?appliedScreen?.tier||desiredTier:shareQuality.value);
};
function adaptScreen(rtt,loss,screenLoss) {
  if (!local.screen || shareQuality.value!=='auto') return;
  // Room congestion can force a downgrade. Promotion requires a fresh
  // receiver report for the presentation itself, even if audio is flowing.
  const measured=Number.isFinite(screenLoss) && Number.isFinite(rtt);
  if (Number.isFinite(screenLoss)) loss=max(loss,screenLoss);
  poor=rtt>180 || loss>3 ? poor+1:0;
  strained=rtt>90 || loss>1.2 ? strained+1:0;
  good=measured && rtt<=140 && loss<2 ? good+1:0;
  excellent=measured && rtt<=75 && loss<.8 ? excellent+1:0;
  let next=desiredTier;
  if (poor>=2) next='hd';
  else if (strained>=2 && desiredTier==='ultra') next='fhd';
  else if (excellent>=6) next='ultra';
  else if (good>=6 && desiredTier==='hd') next='fhd';
  if (next!==desiredTier) setTier(next);
}

let sharing=false;
$('stopShare').onclick = () => stop('screen');
const modal=$('takeover');
function promptShare(text,accept,label) {
  $('question').textContent=text;
  $('approve').textContent=t(label);
  const reply=yes=>{
    modal.close();
    accept(yes);
  };
  $('approve').onclick=()=>reply(true);
  $('decline').onclick=modal.oncancel=()=>reply(false);
  modal.showModal();
}
const denied=()=>meeting.guest_screen_share_allowed===false && !['host','co_host','member'].includes(me()?.role);
$('share').onclick = () => {
  if (local.screen) return stop('screen');
  if (sharing || !self) return;
  if (denied()) return toast(screenDenied);
  if ([...peers.values()].some(p=>p.peer_id!==self && p.screen_sharing)) {
    if (!send('request_screen_share')) return toast(network);
    sharing='pending';
    return toast('Awaiting approval…|等待对方确认…');
  }
  capture();
};
async function capture(approved=false) {
  const serial=++seq.screen;
  sharing=true;
  const cap=ideal=>({ideal,max:ideal});
  const demo=flag('simscreen') || !md?.getDisplayMedia;
  try {
    let track;
    if (demo) track=animation(640,10,demoFrame);
    else {
      let stream, fallback=false;
      try {
        stream=await md.getDisplayMedia({video:{cursor:'always',frameRate:cap(60),
          width:cap(2560),height:{ideal:1440,max:1600}},audio:false});
      } catch (error) {
        // Never retry permission refusal or dismissal.
        if (serial!==seq.screen || !['OverconstrainedError','TypeError','NotSupportedError'].includes(error.name)) throw error;
        stream=await md.getDisplayMedia({video:true,audio:false});
        fallback=true;
      }
      track=stream.getVideoTracks()[0];
      if (fallback && serial===seq.screen) {
        try {
          await track.applyConstraints({width:{max:2560},height:{max:1600},frameRate:{max:60}});
        } catch {} // The sender still bounds oversized inputs on both axes.
      }
    }
    if (serial!==seq.screen) return track.stop();
    setTrack('screen',track);
    $('demoLabel').hidden=!demo;
  } catch (e) {
    if (serial!==seq.screen) return;
    if (approved && /NotAllowed|InvalidState/.test(e.name))
      promptShare(t('Approved. Choose a screen.|已同意，请选择屏幕'),
        yes=>yes && capture(),'Choose Screen|选择共享屏幕');
    else toast('Cancelled|已取消');
  } finally {
    if (serial===seq.screen) sharing=false;
  }
}
md?.addEventListener?.('devicechange',devices);
coarse.addEventListener?.('change',flipButtons);
document.addEventListener('pointerdown',health);

let ws, pc, heartbeat, authTimeout, self, raised=false, drawer, gallery=true, started;
const peers = new Map(), remote = new Map(), tiles = new Map();
function send(type, fields={}) {
  if (ws?.readyState!==1) return false;
  ws.send(JSON.stringify({type,...fields}));
  return true;
}
function updateMedia() {
  const media = {audio_muted:!micEnabled(),video_muted:!local.video,screen_sharing:!!local.screen};
  if (me()) Object.assign(me(),media,{hand_raised:raised});
  remember();
  if (self) send('update_media_state',media);
  controls();
  render();
}
function syncClock(info) {
  meeting=info;
  const current=now();
  // Translate server time into the local clock once per snapshot.
  const offset=typeof info.server_now_ms==='number'?info.server_now_ms-current:0;
  started=typeof info.live_started_at_ms==='number'?info.live_started_at_ms-offset:current;
  tick();
}
function tick() {
  const s=max(0,floor((now()-started)/1000));
  const parts=[floor(s/60)%60,s%60];
  if (s>=3600) parts.unshift(floor(s/3600));
  const clock=parts.map(n=>String(n).padStart(2,'0')).join(':');
  if (clockNode.textContent!==clock) clockNode.textContent=clock;
}
function connect(result) {
  const waiting = result.state==='waiting';
  const ticket = waiting?result.wait_ticket:result.session_ticket;
  if (!ticket) return finish(network);
  if (waiting) {
    notice(wait);
    $('subject').textContent = result.meeting_title || meeting?.title || format(code);
  }
  else {
    sessionTicket=ticket;
    remember();
    connecting.hidden=false;
    quality();
    syncClock(result.meeting || meeting || {});
    show('stage');
    controls();
    render();
  }
  disposeSocket();
  let socket;
  try {
    const url = new URL(result.ws_url || '/api/v1/ws',activeEdgeBase || location.href);
    // Older nodes advertise an absolute public WS URL even for regional joins.
    if (activeEdgeBase && (url.host===location.host ||
        canonicalBase && url.host===new URL(canonicalBase).host)) {
      const edge=new URL(activeEdgeBase);
      url.protocol=edge.protocol;
      url.host=edge.host;
    }
    url.protocol=url.protocol.replace('http','ws');
    url.searchParams.delete('ticket');
    socket = ws = new WebSocket(url);
  }
  catch { return finish(network); }
  authTimeout = setTimeout(()=>finish(network),18000);
  socket.onopen = () => {
    send('auth',{session_ticket:ticket});
    if (waiting) clearTimeout(authTimeout);
    heartbeat = setInterval(()=>send('ping',{ts_ms:now()}),25000);
  };
  socket.onclose = () => finish(network);
  socket.onmessage = e => {
    if (socket!==ws) return;
    let msg;
    try { msg = JSON.parse(e.data); } catch { return; }
    switch (msg.type) {
      case 'recording_state_changed':
        meeting.recording_active=msg.recording_active;
        recordingUI();
        if (msg.by_peer_id!==self) {
          if (msg.recording_active) toast(' started recording| 开启了会议录制',msg.by_name);
          else toast('Recording stopped|录制停止');
        }
        break;
      case 'screen_share_requested': {
        const reply=approved=>{
          send('respond_screen_share_request',{request_id:msg.request_id,approved});
          if (approved) stop('screen');
        };
        if (modal.open || !local.screen) reply(false);
        else promptShare((zh?'「':'')+msg.requester_name+
          t(' wants to share. Yield?|」申请共享，是否让出？'),
          reply,'Yield & Approve|同意让出');
        break;
      }
      case 'screen_share_request_result':
        if (sharing!=='pending') break;
        sharing=false;
        toastBox.textContent='';
        if (msg.approved && !denied()) capture(true);
        else toast(msg.reason==='guest_screen_share_disabled'||denied()?screenDenied:
          'Share declined|共享被拒绝');
        break;
      case 'waiting_guest_arrived':
        if (moderator()) {
          waitingGuests.set(msg.wait_id,msg.display_name);
          members();
        }
        break;
      case 'waiting_room_decision':
        if (!waiting) break;
        if (!msg.admitted) return finish('Entry denied|入会被拒绝');
        return connect({...result,state:'joined',session_ticket:msg.session_ticket});
      case 'welcome':
        clearTimeout(authTimeout);
        syncClock(msg.meeting);
        self = msg.self_peer_id;
        for (const p of msg.participants) {
          if (p.unmute_blocked) p.audio_muted=true;
          peers.set(p.peer_id,p);
        }
        if (!peers.has(self)) peers.set(self,result.self_participant || {peer_id:self,display_name:nickname.value});
        if (page!=='stage') show('stage');
        syncAgents(agents.length?agents:me().personal_agents);
        if (me().unmute_blocked) mute(me());
        updateMedia();
        if (!pc) startRTC(msg.ice_servers?.length ? msg.ice_servers : result.ice_servers || []);
        break;
      case 'sdp_offer': case 'sdp_answer': case 'ice_candidate':
        if (pc) signal(msg);
        break;
      case 'peer_joined':
        peers.set(msg.participant.peer_id,msg.participant);
        if (msg.participant.unmute_blocked) mute(msg.participant);
        render();
        break;
      case 'peer_left':
        if (msg.peer_id===self) return finish(network);
        for (const r of remote.values()) if (r.owner===msg.peer_id) forget(r.track);
        peers.delete(msg.peer_id);
        render();
        break;
      case 'peer_media_updated': {
        const p=peers.get(msg.peer_id);
        if (!p) break;
        if (msg.peer_id===self && 'screen_sharing' in msg) {
          if (local.screen && !msg.screen_sharing) stop('screen');
          msg.screen_sharing=!!local.screen;
        }
        // The meter samples speaking_level. Keep focused roster buttons mounted between samples.
        const changed=['unmute_blocked','audio_muted','video_muted','screen_sharing','hand_raised']
          .some(key=>key in msg && p[key]!==msg[key]);
        Object.assign(p,msg);
        if (!changed) break;
        if (p.unmute_blocked) mute(p);
        if (msg.peer_id===self && 'hand_raised' in msg) {
          raised = msg.hand_raised;
          controls();
        }
        render();
        break;
      }
      case 'peer_agents_updated':
        if (msg.peer_id===self) syncAgents(msg.personal_agents||[],true);
        else Object.assign(peers.get(msg.peer_id)||{},msg);
        render();
        break;
      case 'peer_role_updated': changeRole(msg.peer_id,msg.role); break;
      case 'host_claim_result':
        if (msg.approved) {
          knownHostPin=msg.host_passcode || enteredPin;
          changeRole(self,'host');
          toast('You are the host|您已成为主持人');
        } else toast(msg.reason==='too_many_attempts'?'Too many attempts. Try later|尝试次数过多，请稍后再试':'Incorrect host PIN|主持人密码错误');
        pendingClaim('');
        break;
      case 'chat_broadcast': chat(msg); break;
      case 'host_control_applied': control(msg.command); break;
      case 'kicked': case 'meeting_ended': finish(ended); break;
      case 'error':
        if (sharing==='pending') sharing=false;
        if (enteredPin) pendingClaim('');
        if (!self) return finish('Cannot join|无法入会');
        if (msg.code==='muted_by_host') {
          mute(me(),true);
          render();
          return toast(noMic);
        }
        if (msg.code==='guest_screen_share_disabled') {
          stop('screen');
          return toast(screenDenied);
        }
        toast('Request failed|请求失败');
    }
  };
}
const whisper=$('whisper'), panel=$('agents'), privateBar=$('private'), input=$('instruction'), reply=$('reply');
let privateMode=false, resumePublicMic=false, speech, tail;
const supplied=window.HAGENCY_PERSONAL_AGENTS;
const availableAgents=new Map();
for (const entry of Array.isArray(supplied)?supplied:[]) {
  const name=typeof entry==='string' && entry.trim();
  if (!name || availableAgents.has(name)) continue;
  const item=el('label',name), check=el('input');
  check.type='checkbox';
  check.value=name;
  availableAgents.set(name,check);
  item.prepend(check);
  panel.append(item);
}
whisper.hidden=panel.hidden=!availableAgents.size;
panel.onchange=()=>{
  reply.textContent='';
  syncAgents(null);
  render();
};
function syncAgents(selected,fromHost) {
  if (!availableAgents.size) return;
  agents=[];
  for (const [name,check] of availableAgents) {
    if (selected!==null) check.checked=selected?.includes(name);
    if (check.checked) agents.push(name);
  }
  me().personal_agents=agents;
  me().personal_agent_count=agents.length;
  // The user may still be dictating. Losing the last recipient must never open
  // the room mic, even during the normal stop delay.
  if (privateMode && !agents.length) {
    endWhisper(false);
    stop('audio');
  }
  if (!fromHost) send('update_personal_agents',{agents});
  remember();
}
// Private requests stay in this tab. Local companions may respond without room signaling.
function instruct(text) {
  if (!privateMode || !text) return;
  const recipients=agents;
  const answer=value=>{
    if (privateMode && agents===recipients) reply.textContent=recipients.join(', ')+' · '+value;
  };
  reply.textContent='';
  if (/attendees|谁在|参会人/i.test(text)) answer([...peers.values()].map(p=>p.display_name).join(', '));
  if (/elapsed|duration|时长|多久/i.test(text)) answer(clockNode.textContent);
  window.dispatchEvent(new CustomEvent('hagency-whisper',{detail:{agents:[...agents],text,answer}}));
  input.value='';
}
privateBar.onsubmit=e=>{e.preventDefault();instruct(input.value.trim())};
function stopSpeech() {
  clearTimeout(tail);
  speech?.abort();
  speech=tail=null;
}
function endWhisper(restore) {
  stopSpeech();
  privateMode=resumePublicMic=false;
  input.value=reply.textContent='';
  privateBar.hidden=true;
  $('list').prepend(panel);
  if (restore && local.audio) local.audio.enabled=true;
}
whisper.onclick=()=>{
  if (!self || !availableAgents.size || tail) return;
  if (privateMode) {
    stopSpeech();
    tail=setTimeout(()=>{
      endWhisper(resumePublicMic);
      updateMedia();
    },150);
    return;
  }
  if (!agents.length) {
    openDrawer('people',true);
    panel.open=true;
    return toast('Select an Agent first|请先勾选随行 Agent');
  }
  // Silence the published sender before initiating speech recognition.
  privateMode=true;
  resumePublicMic=micEnabled();
  ++seq.audio;
  if (resumePublicMic) local.audio.enabled=false;
  updateMedia();
  privateBar.hidden=false;
  panel.open=false;
  privateBar.prepend(panel);
  try {
    const r=new (window.SpeechRecognition||window.webkitSpeechRecognition)();
    r.lang=document.documentElement.lang;
    r.continuous=true;
    r.onresult=e=>{if (speech===r) instruct(e.results[e.resultIndex][0].transcript)};
    r.start();
    speech=r;
  } catch {}
};
const noMic='The host disabled self-unmute.|主持人已禁止您自行开麦';
let allBlocked=false;
function mute(p,blocked=p.unmute_blocked) {
  p.unmute_blocked=blocked;
  p.audio_muted=true;
  // Invalidate pending permission requests as well as active capture.
  if (p===me()) {
    if (local.audio) stop('audio');
    else ++seq.audio;
  }
}
function changeRole(id,role) {
  const p=peers.get(id);
  if (!p) return;
  const wasModerator=moderator(p);
  p.role=role;
  if (moderator(p)) p.unmute_blocked=false;
  else if (wasModerator) p.unmute_blocked=allBlocked;
  if (id===self) {
    if (role!=='host') knownHostPin='';
    if (!moderator(p)) {
      waitingGuests.clear();
      if (drawer==='exit') openDrawer(null);
    }
  }
  if (p.unmute_blocked) mute(p);
  render();
}
function control(c) {
  const mine = c.peer_id===self, p=peers.get(c.peer_id);
  switch (c.action) {
    case 'admit_all_waiting': waitingGuests.clear(); members(); break;
    case 'admit_waiting': case 'reject_waiting':
      waitingGuests.delete(c.wait_id);
      members();
      break;
    case 'mute_all':
      allBlocked=!c.allow_self_unmute;
      for (const peer of peers.values()) if (!moderator(peer)) mute(peer,allBlocked);
      render();
      break;
    case 'mute_peer': case 'request_unmute': case 'set_peer_unmute_allowed':
      if (!p) break;
      if (c.action==='mute_peer') mute(p);
      else if (c.allow_self_unmute===false) mute(p,true);
      else {
        p.unmute_blocked=false;
        if (mine && c.action==='request_unmute') toast('Please unmute|主持人邀请开麦');
      }
      render();
      break;
    case 'kick_peer': if (mine) finish('Removed by host|主持人已将你移出会议',true); break;
    case 'set_guest_screen_share':
      meeting.guest_screen_share_allowed = c.allowed;
      if (!c.allowed && me()?.role==='guest') stop('screen');
      render();
      break;
    case 'set_locked': meeting.locked = c.locked; members(); break;
    case 'set_co_host': changeRole(c.peer_id,c.is_cohost?'co_host':'member'); break;
    case 'end_meeting_for_all': finish(ended);
  }
}
function disposeSocket() {
  clearInterval(heartbeat);
  clearTimeout(authTimeout);
  if (ws) {
    ws.onclose = ws.onopen = ws.onmessage = null;
    ws.close();
    ws = null;
  }
}
function finish(pair,clear=false) {
  if (clear || pair===ended) clearSession();
  sessionTicket=null;
  endWhisper();
  agents=[];
  stopRecording();
  notice(pair);
  disposeSocket();
  self = null;
  clearInterval(sampler);
  pop.hidden=true;
  pc?.close();
  pc = null;
  signal = publish = retuneScreen = null;
  for (const k of [...kinds,'screen']) stop(k);
  for (const track of remote.keys()) forget(track);
  ctx?.close().catch(()=>{});
  ctx = null;
  knownHostPin='';
  pendingClaim('');
  allBlocked=false;
  peers.clear();
  waitingGuests.clear();
  searchBox.value='';
  members();
  tiles.clear();
  $('grid').replaceChildren();
  $('hero').replaceChildren();
  historyBox.replaceChildren();
  composer.value = pin.value = '';
  enteredPasscode=null;
  toastBox.textContent = '';
  chatButton.classList.remove('dot');
  listen.hidden = query('aside').hidden = true;
  drawer = speaker = previousScreen = null;
  pinShare=false;
  gallery=true;
  raised = false;
}
const leave=()=>finish('You left|您已离开会议',true);
$('only').onclick=leave;
$('end').onclick=()=>{ if (moderator()) { clearSession(); command('end_meeting_for_all'); } };
$('leave').onclick=()=>{
  if (!moderator()) return leave();
  if (peers.size>1) return openDrawer('exit');
  command('end_meeting_for_all');
  finish(ended);
};
window.addEventListener('pagehide',()=>{ if (page!=='entry') finish('Closed|已关闭'); });

// Reserve stable uplink slots so mute, camera flips and sharing only replace tracks.
// The SFU negotiates separate send-only downlinks with peer_id[-screen] as msid.
let publish, signal;
function startRTC(iceServers) {
  let rtc;
  try { rtc = pc = new RTCPeerConnection({iceServers}); }
  catch { connecting.hidden=true; return toast(unavailableRTC); }
  const pending = [];
  const display = new MediaStream();
  let chain = Promise.resolve();
  let ignoreOffer = false;
  function queue(fn) {
    chain = chain.then(()=>rtc===pc && fn()).catch(()=>{
      if (rtc===pc) toast(unavailableRTC);
    });
  }
  function describe() {
    if (rtc!==pc) return;
    const desc = rtc.localDescription;
    // Label the presentation m-line for SFUs even if no screen is shared yet.
    const id=/^[\w.-]+$/.test(self)?self+'-screen':display.id;
    const mid='a=mid:'+slots.screen.mid+'\r\n';
    // Keep the browser's track identifier but normalize the stream on this m-line.
    const sdp=desc.sdp.split('\nm=').map(part=>{
      if (part.startsWith('video ')) part=preferVideoSdp(part);
      if (!part.includes(mid)) return part;
      let msid='';
      if (local.screen && !part.includes('a=msid:')) msid='a=msid:'+id+' '+local.screen.id+'\r\n';
      return part.replace(mid,mid+'a=content:slides\r\n'+msid).replace(/a=msid:\S+/,'a=msid:'+id);
    }).join('\nm=').split(display.id).join(id);
    described=sdp.includes('a=msid:'+id+' ');
    send('sdp_'+desc.type,{sdp});
  }
  rtc.onicecandidate = ({candidate:c}) => {
    if (c && rtc===pc) send('ice_candidate',{
      candidate:c.candidate,sdp_mid:c.sdpMid,sdp_mline_index:c.sdpMLineIndex
    });
  };
  rtc.onconnectionstatechange = () => {
    if (rtc!==pc) return;
    connecting.hidden=rtc.connectionState==='connected';
    if (rtc.connectionState==='failed') {
      toast(unavailableRTC);
      rtc.restartIce?.();
    }
  };
  let slides, described=false;
  rtc.ontrack = e => {
    if (rtc!==pc) return;
    if (e.track.kind==='video')
      for (const key of ['jitterBufferTarget','playoutDelayHint'])
        try { if (key in e.receiver) e.receiver[key]=0; } catch {}
    receive(e,slides);
  };
  retuneScreen=()=>{
    const gen=screenGen;
    queue(()=>gen===screenGen && tune('screen'));
  };
  async function tune(k) {
    const share=k==='screen', gen=screenGen, target=desiredTier;
    const sender=slots[k].sender;
    if (share && (!local.screen || sender.track!==local.screen)) return;
    const current=()=>rtc===pc && gen===screenGen && local.screen?.readyState==='live';
    try {
      const capture=share && screenCapture();
      if (share) {
        observedCapture=capture;
        if (appliedScreen?.tier===target && sameCapture(appliedScreen,capture)) {
          showTier();
          return;
        }
      }
      const params=sender.getParameters();
      if (!params.encodings?.length) throw new Error('Encoder not negotiated');
      const tier=screenTiers[target];
      for (const enc of params.encodings) {
        enc.maxFramerate=share?tier.fps:30;
        enc.maxBitrate=share?tier.bitrate:2_000_000;
        if (share) enc.scaleResolutionDownBy=max(1,capture.width/tier.width,capture.height/tier.height);
      }
      if (share) params.degradationPreference='balanced';
      await sender.setParameters(params);
      if (share && current()) {
        appliedScreen={...capture,tier:target};
        retryIn=retryCount=0;
        showTier();
      }
    } catch {
      if (!share || !current() || target!==desiredTier) return;
      // Four retries after 1, 2, 4 and 8 stats ticks. A new negotiation
      // may retry sooner without re-opening capture or flooding the queue.
      retryIn=retryCount<4 ? 2**retryCount++ : 0;
      showTier();
    }
  }
  async function negotiate() {
    if (rtc.signalingState!=='stable') return;
    await rtc.setLocalDescription(await rtc.createOffer());
    describe();
    await tune('screen');
  }
  rtc.onnegotiationneeded=()=>queue(negotiate);
  publish=k=>queue(async()=>{
    const track=local[k], slot=slots[k], screen=k==='screen';
    try {
      if (screen) {
        for (const old of display.getTracks()) display.removeTrack(old);
        if (track) {
          display.addTrack(track);
          slot.sender.setStreams?.(display);
          slot.direction='sendonly';
        }
      }
      await slot.sender.replaceTrack(track);
      if (track && k!=='audio') await tune(k);
      if (screen && track && !described) await negotiate();
    } catch (e) {
      if (rtc===pc && track && track===local[k]) stop(k);
      throw e;
    }
  });
  signal = msg => queue(async () => {
    if (msg.type==='ice_candidate') {
      if (ignoreOffer) return;
      const ice = {candidate:msg.candidate,sdpMid:msg.sdp_mid,sdpMLineIndex:msg.sdp_mline_index};
      if (!rtc.remoteDescription) pending.push(ice);
      else await rtc.addIceCandidate(ice);
      return;
    }
    const offer = msg.type==='sdp_offer';
    const collision = offer && rtc.signalingState==='have-local-offer';
    // Always yield to ICE-lite SFU offers. On the two-party relay choose one
    // polite peer deterministically if both browsers make an offer at once.
    const other = [...peers.keys()].find(id=>id!==self);
    ignoreOffer = collision && !msg.sdp.includes('a=ice-lite') && peers.size===2 && self<other;
    if (ignoreOffer) return;
    if (collision) {
      await rtc.setLocalDescription({type:'rollback'});
    }
    if (!offer && rtc.signalingState!=='have-local-offer') return;
    // Browsers can strip a=content:slides from the normalized remoteDescription.
    slides = msg.sdp.split('\nm=').find(part=>part.includes('a=content:slides'))
      ?.match(/a=mid:([^\r\n]+)/)?.[1];
    await rtc.setRemoteDescription({type:offer?'offer':'answer',sdp:msg.sdp});
    if (offer) {
      await rtc.setLocalDescription(await rtc.createAnswer());
      describe();
    }
    await tune('video');
    await tune('screen');
    while (pending.length) await rtc.addIceCandidate(pending.shift());
    if (local.screen && !described) await negotiate();
  });
  const slots = {};
  try {
    const camera = new MediaStream();
    for (const k of [...kinds,'screen']) {
      const stream = k==='screen'?display:camera;
      if (local[k]) stream.addTrack(local[k]);
      slots[k] = rtc.addTransceiver(local[k] || (k==='screen'?'video':k),{
        direction:'sendonly',streams:[stream]
      });
      if (k!=='audio') preferH264(slots[k]);
    }
  } catch { toast(unavailableRTC); }
  monitor(rtc,slots.screen);
}
// Sort primaries stably, then attach any RTX payloads to their apt.
// Browser capabilities may expose a single generic RTX without payload IDs.
function videoOrder(items, id, h264, fmtp) {
  const rank=item=>{
    if (!h264(item)) return 4;
    const line=fmtp(item);
    if (!/packetization-mode=1\b/i.test(line)) return 3;
    return /profile-level-id=42e0/i.test(line)?0:/profile-level-id=4200/i.test(line)?1:2;
  };
  const order=[...items].sort((a,b)=>rank(a)-rank(b));
  const base=item=>{
    const apt=/\bapt=(\d+)/i.exec(fmtp(item))?.[1];
    return apt && items.find(c=>String(id(c))===apt) || item;
  };
  return [...order].sort((a,b)=>order.indexOf(base(a))-order.indexOf(base(b)));
}
function preferH264(slot) {
  try {
    const codecs=window.RTCRtpReceiver?.getCapabilities?.('video')?.codecs ||
      window.RTCRtpSender?.getCapabilities?.('video')?.codecs || [];
    slot.setCodecPreferences(videoOrder(codecs,c=>c.preferredPayloadType??c.payloadType,
      c=>/^video\/H264$/i.test(c.mimeType),c=>c.sdpFmtpLine));
  } catch {} // describe() applies the same order even if this API rejects it.
}
function preferVideoSdp(part) {
  const formats={},h264={};
  for (const [,pt,line] of part.matchAll(/^a=fmtp:(\d+) (.*)/gm)) formats[pt]=line;
  for (const [,pt] of part.matchAll(/^a=rtpmap:(\d+) H264\//gim)) h264[pt]=true;
  return part.replace(/^(video \S+ \S+ )(.+)/,(_,prefix,ids)=>
    prefix+videoOrder(ids.trim().split(/\s+/),pt=>pt,pt=>h264[pt],pt=>formats[pt]).join(' '));
}
function receive({track,streams,transceiver},slides) {
  if (remote.has(track)) return;
  const id = streams[0]?.id || track.id;
  let screen = /-screen(?:-|$)/.test(id);
  let owner = [...peers.keys()].find(p=>id===p || id.startsWith(p+'-'));
  if (!owner && peers.size===2 && !pc.remoteDescription.sdp.includes('a=ice-lite')) {
    owner = [...peers.keys()].find(p=>p!==self);
    screen = !!slides && transceiver.mid===slides;
  }
  owner ||= id.replace(/-screen$/,'');
  const r = {track,owner,screen};
  remote.set(track,r);
  if (track.kind==='audio') {
    measure(track);
    const audio = r.audio = el('audio');
    audio.autoplay = true;
    document.body.append(audio);
    attach(audio,track);
  }
  track.onended = () => { forget(track); render(); };
  track.onmute = track.onunmute = render;
  render();
}
function forget(track) {
  const r = remote.get(track);
  if (!r) return;
  track.onmute = track.onunmute = track.onended = null;
  if (r.audio) {
    attach(r.audio,null);
    r.audio.remove();
    unmeasure(track);
  }
  remote.delete(track);
}

const pill=$('netPill'), pop=$('netPop'), connecting=$('connecting');
let sampler;
pill.onclick=()=>pop.hidden=!pop.hidden;
pill.onblur=()=>pop.hidden=true;
function quality([rtt,jitter,up,down,tx,rx]=[],video='',protocol='') {
  const loss=max(up,down);
  const grade=rtt==null?0:rtt<=80&&jitter<=15&&loss<=1?4:
    rtt<=150&&jitter<=30&&loss<=3?3:rtt<=300&&jitter<=60&&loss<=8?2:1;
  const label=t(['Measuring…|测量中…','Poor|较差','Fair|一般','Good|良好','Excellent|极佳'][grade]);
  const ms=n=>round(n)+' ms';
  pill.title=t('Network|网络')+' · '+label;
  pill.textContent='';
  for (let i=1;i<=4;i++) {
    const bar=el('i');
    bar.style.height=i*4+'px';
    bar.style.background=i>grade?'#526175':grade>2?'#10b981':grade===2?'orange':'#f87171';
    pill.append(bar);
  }
  pill.append(grade?ms(rtt):'—');
  const pair=(a,b,unit)=>'  ↑ '+a.toFixed(1)+unit+' / ↓ '+b.toFixed(1)+unit;
  pop.textContent=pill.title;
  if (grade) pop.append('\n'+t('RTT |延迟 ')+ms(rtt)+' · '+t('Jitter |抖动 ')+ms(jitter)+
    '\n'+t('Loss|丢包')+pair(up,down,'%')+'\n'+t('Bitrate|码率')+pair(tx,rx,' Mbps')+
    '\n'+video+' · '+protocol);
}
// A remote-inbound timestamp tracks the last RTCP report, which may be
// reused across polls. Do not infer zero loss from a missing or stale report.
function presentationLoss(stats,last,slot) {
  const track=slot?.sender.track;
  if (!last || !track || track!==local.screen) return;
  for (const out of stats.values()) {
    if (out.type!=='outbound-rtp' || out.kind==='audio') continue;
    const source=out.trackIdentifier ?? stats.get(out.mediaSourceId)?.trackIdentifier;
    if (source!=null ? source!==track.id : slot.mid==null || slot.mid!==out.mid) continue;
    const prior=last.get(out.id);
    if (!(out.timestamp>prior?.timestamp) || prior.ssrc!==out.ssrc) continue;
    const packets=out.packetsSent-prior.packetsSent;
    if (!(packets>0 || out.bytesSent>prior.bytesSent)) continue;
    const remote=stats.get(out.remoteId) || [...stats.values()].find(r=>
      r.type==='remote-inbound-rtp' && (r.localId===out.id || out.ssrc!=null && r.ssrc===out.ssrc));
    if (remote?.type!=='remote-inbound-rtp') continue;
    const old=last.get(remote.id);
    if (!old || old.ssrc!==remote.ssrc || !(remote.timestamp>old.timestamp)) continue;
    if (remote.reportsReceived!=null && !(remote.reportsReceived>old.reportsReceived)) continue;
    if (Number.isFinite(remote.fractionLost)) return 100*remote.fractionLost;
    if (packets>0) return 100*max(0,remote.packetsLost-old.packetsLost)/packets;
  }
}
function monitor(rtc,screenSlot) {
  let last,avg,busy,lastGen;
  const timer=sampler=setInterval(async()=>{
    if (rtc.connectionState==='closed') return clearInterval(timer);
    if (busy || rtc!==pc) return;
    busy=true;
    const gen=screenGen;
    try {
      const capture=local.screen && screenCapture();
      if (capture && observedCapture && !sameCapture(observedCapture,capture)) {
        // A resized window is a new encoder target even on the same track.
        observedCapture=capture;
        retryIn=retryCount=0;
        retuneScreen?.();
      } else if (retryIn>0 && --retryIn===0) retuneScreen?.();
      const stats=await rtc.getStats();
      if (pc!==rtc || gen!==screenGen) return;
      if (lastGen!==gen) {
        last=undefined;
        lastGen=gen;
      }
      let pair,fallback,jitter=0,tx=0,rx=0,sent=0,received=0,lost=0,remoteLost=0,video,fps;
      for (const r of stats.values()) {
        const old=last?.get(r.id);
        const delta=k=>max(0,r[k]-old?.[k]||0);
        const elapsed=r.timestamp-old?.timestamp;
        const rate=(k,scale=.008)=>elapsed>0?delta(k)*scale/elapsed:0;
        switch (r.type) {
          case 'transport': pair ||= stats.get(r.selectedCandidatePairId); break;
          case 'candidate-pair': if (r.nominated && r.state==='succeeded') fallback=r; break;
          case 'outbound-rtp':
            tx+=rate('bytesSent');
            if (elapsed>0) sent+=delta('packetsSent');
            break;
          case 'remote-inbound-rtp':
            remoteLost+=delta('packetsLost');
            break;
          case 'inbound-rtp':
            rx+=rate('bytesReceived');
            received+=delta('packetsReceived');
            lost+=delta('packetsLost');
            jitter=max(jitter,r.jitter||0);
        }
        if ((r.type==='inbound-rtp'||r.type==='outbound-rtp') && r.frameWidth>(video?.frameWidth||0)) {
          video=r;
          fps=r.framesPerSecond??rate(r.framesDecoded==null?'framesEncoded':'framesDecoded',1000);
        }
      }
      const baseline=!last;
      const screenLoss=presentationLoss(stats,last,screenSlot);
      last=stats;
      pair ||= fallback;
      const candidate=stats.get(pair?.localCandidateId);
      const rtt=pair?.currentRoundTripTime;
      const up=min(100,100*remoteLost/(sent||1)), down=100*lost/(received+lost||1);
      adaptScreen(rtt==null?NaN:rtt*1000,baseline?NaN:max(up,down),screenLoss);
      if (rtt==null) return quality();
      avg=[rtt*1000,jitter*1000,up,down,tx,rx]
        .map((v,i)=>avg?.[i]!=null?avg[i]*.7+v*.3:v);
      quality(avg,video?video.frameWidth+'×'+video.frameHeight+' @ '+round(fps)+'fps':'—',
        candidate?.protocol?candidate.protocol.toUpperCase()+' '+candidate.candidateType:'—');
      // The first report has no packet or byte deltas to smooth.
      if (baseline) avg.length=2;
    } catch { if (pc===rtc && gen===screenGen) resetAdaptation(); } finally { busy=false; }
  },1000);
}

let speaker, lastChange=0;
setInterval(()=>{
  if (page==='lobby') query('#meter i').style.width = level(local.audio)*100+'%';
  if (page!=='stage') return;
  tick();
  let loudest, peak=.09;
  const levels = new Map([[self,level(local.audio)]]);
  for (const r of remote.values()) if (r.audio) levels.set(r.owner,level(r.track));
  for (const [id,p] of peers) {
    const volume = p.audio_muted?0:max(levels.get(id)||0,p.speaking_level||0);
    if (volume>peak) { loudest=id; peak=volume; }
    toggle(tiles.get(id),'active',volume>.09);
    toggle(rows.get(id),'speaking',volume>.09);
  }
  if (loudest && loudest!==speaker && now()-lastChange>1000) {
    speaker=loudest;
    lastChange=now();
    if (!gallery) layout();
  }
},120);
function zoom(video) {
  let scale=1, x=0, y=0, last;
  function apply(next,dx=0,dy=0) {
    scale = min(5,max(1,next));
    const bound = (v,w)=>Math.sign(v)*min(Math.abs(v),w*(scale-1)/2);
    x = bound(x+dx,video.clientWidth);
    y = bound(y+dy,video.clientHeight);
    video.style.transform = 'translate('+x+'px,'+y+'px) scale('+scale+')';
  }
  video.onpointerdown=e=>{
    if (e.pointerType==='mouse' && scale>1) video.setPointerCapture(e.pointerId);
  };
  video.onpointermove=e=>{
    if (e.pointerType==='mouse' && e.buttons && video.hasPointerCapture(e.pointerId))
      apply(scale,e.movementX,e.movementY);
  };
  video.onwheel = e => {
    e.preventDefault();
    apply(scale*Math.exp(-e.deltaY/400));
  };
  function points(touches) {
    const [a,b=a] = touches;
    return [(a.clientX+b.clientX)/2,(a.clientY+b.clientY)/2,Math.hypot(a.clientX-b.clientX,a.clientY-b.clientY)||1];
  }
  video.ontouchstart = video.ontouchend = e => last=e.touches.length?points(e.touches):null;
  video.ontouchmove = e => {
    if (!last) return;
    e.preventDefault();
    const p = points(e.touches);
    apply(scale*p[2]/last[2],p[0]-last[0],p[1]-last[1]);
    last=p;
  };
  video.ondblclick = () => apply(1);
}
const roles={host:'Host|主持人',co_host:'Co-host|联席主持',member:'Member|成员',guest:'Guest|访客'};
function statusIcon(key,label,off) {
  const mark=el('i','',key);
  icon(mark,key,null,off);
  mark.setAttribute('role','img');
  mark.setAttribute('aria-label',mark.title=t(label));
  return mark;
}
const me=()=>peers.get(self);
const moderator=(p=me())=>['host','co_host'].includes(p?.role);
const host=()=>me()?.role==='host';
const claim=$('claimHostBtn'), box=$('claimHostBox'), hostPin=$('hostPin'), secret=$('secret');
let knownHostPin='', enteredPin='';
function pendingClaim(value) {
  enteredPin=value;
  $('claimHostSubmit').disabled=!!value;
}
function closeClaim() {
  box.hidden=true;
  hostPin.value='';
}
claim.onclick=()=>{
  if (!box.hidden) return closeClaim();
  box.hidden=false;
  hostPin.focus();
};
box.onreset=closeClaim;
box.onsubmit=e=>{
  e.preventDefault();
  if (enteredPin || host()) return;
  if (!/^\d{6}$/.test(hostPin.value)) return toast('Enter 6 digits|请输入6位数字');
  if (!send('claim_host',{host_passcode:hostPin.value})) return toast(network);
  pendingClaim(hostPin.value);
  hostPin.value='';
};
secret.onclick=()=>copy(knownHostPin,'Copied|已复制');
const waitingGuests=new Map(), rows=new Map();
const command=(action,fields)=>send('host_control',{command:{action,...fields}});

function action(label,kind,fields) {
  const button=el('button',t(label));
  button.onclick=()=>{
    if (kind==='kick_peer' && !confirm(t(label)+' · '+peers.get(fields.peer_id).display_name+'?')) return;
    command(kind,fields);
  };
  return button;
}
function person(name) {
  const item=el('p');
  const badge=el('span','','avatar');
  avatar(badge,name);
  item.append(badge);
  return item;
}
function agentBadge(p,bot) {
  const count=p.personal_agent_count;
  bot.hidden=!(count>0);
  bot.textContent=bot.hidden?'':'✦ '+count+' Agent';
  bot.title=(p.personal_agents||[]).join(', ');
  return bot;
}
function row(p,name,role) {
  const id=p.peer_id;
  const item=person(p.display_name);
  rows.set(id,item);
  const caption=el('span',name);
  caption.title=name;
  const tags=el('small');
  tags.append(el('b',role),' ',agentBadge(p,el('b')));
  if (p.unmute_blocked) tags.append(el('strong',t('Blocked|已禁麦'),'off'));
  const icons=el('span','','icons');
  for (const [on,key,label] of [
    [p.hand_raised,'hand','Raised|已举手'],
    [p.screen_sharing,'share','Sharing|共享屏幕']
  ]) if (on) {
    tags.append(' '+t(label));
    icons.append(statusIcon(key,label));
  }
  tags.append(el('em',' '+t('Speaking|发言中')));
  caption.append(tags);
  icons.append(statusIcon('mic',p.audio_muted?'Muted|已静音':'Mic on|开麦',p.audio_muted),
    statusIcon('video',p.video_muted?'Camera off|视频关闭':'Camera on|视频开启',p.video_muted));
  item.append(caption,icons);
  toggle(item,'speaking',tiles.get(id)?.classList.contains('active'));
  if (moderator() && id!==self && p.role!=='host' &&
      (p.role!=='co_host'||host())) {
    const buttons=el('span','','actions');
    const target={peer_id:id};
    buttons.append(p.audio_muted?action('Ask to unmute|邀请开麦','request_unmute',target):
      action('Mute|静音','mute_peer',target),
      action(p.unmute_blocked?'Allow mic|解除禁麦':'Block mic|禁麦','set_peer_unmute_allowed',
        {...target,allow_self_unmute:!!p.unmute_blocked}));
    if (host()) buttons.append(action(moderator(p)?'Revoke co-host|取消联席':'Make co-host|设联席',
      'set_co_host',{...target,is_cohost:!moderator(p)}));
    buttons.append(action('Remove|移出','kick_peer',{...target,ban_rejoin:false}));
    item.append(buttons);
  }
  return item;
}
function members() {
  const manage=moderator();
  const count=waitingGuests.size;
  toggle($('people'),'dot',manage && count>0);
  rows.clear();
  const bar=$('bar'), waiting=$('waiting'), roster=$('roster');
  bar.hidden=drawer!=='people'||!manage;
  waiting.replaceChildren();
  roster.replaceChildren();
  claim.hidden=host() || !self;
  if (host() || drawer!=='people') closeClaim();
  secret.hidden=drawer!=='people' || !host() || !knownHostPin;
  $('hostCode').textContent=secret.hidden?'':t('Host PIN: |主持人密码：')+knownHostPin;
  if (drawer!=='people') return;
  if (manage) {
    const allow=meeting.guest_screen_share_allowed;
    const locked=meeting.locked;
    const share=action(allow?'Disable guest sharing|禁止访客共享':'Allow guest sharing|允许访客共享',
      'set_guest_screen_share',{allowed:!allow});
    share.id='hostShare';
    bar.replaceChildren(action('Mute all|全员静音','mute_all',{allow_self_unmute:true}),
      action(locked?'Locked|已锁定':'Lock|锁定会议','set_locked',{locked:!locked}),
      action('Block all mics|全员禁麦','mute_all',{allow_self_unmute:false}),share);
    if (count) {
      const heading=el('div',t('Waiting room|等候室')+' ('+count+')');
      heading.append(action('Admit all|全部准入','admit_all_waiting'));
      waiting.append(heading);
      for (const [wait_id,name] of waitingGuests) {
        const item=person(name);
        item.append(el('span',name),action('Admit|准入','admit_waiting',{wait_id}),
          action('Reject|拒绝','reject_waiting',{wait_id}));
        waiting.append(item);
      }
    }
  }
  const filter=searchBox.value.trim().toLowerCase();
  for (const p of peers.values()) {
    const role=roles[p.role]||roles.guest;
    if ((p.display_name+' '+role).toLowerCase().includes(filter))
      roster.append(row(p,displayName(p),t(role)));
  }
  if (!rows.size) roster.textContent=t('No matches|未找到参会成员');
}
const displayName=p=>p.display_name+(p.peer_id===self?t(' (You)|（我）'):'');
searchBox.oninput=members;
function render() {
  if (page!=='stage') return;
  const keep = new Set();
  function tile(id,p,track,screen=false) {
    keep.add(id);
    let box = tiles.get(id);
    if (!box) {
      box = el('div','',screen?'tile screen':'tile');
      const v = el('video');
      v.muted = v.autoplay = v.playsInline = true;
      v.setAttribute('webkit-playsinline','');
      if (screen) zoom(v);
      box.append(el('span','','avatar'),v,el('small'),el('b'));
      $('grid').append(box);
      tiles.set(id,box);
    }
    const [badge,v,label,bot] = box.children;
    agentBadge(p,bot);
    avatar(badge,p.display_name);
    v.hidden = !track || track.muted;
    toggle(v,'mirror',!screen && (id===self || !self) && !sim.checked && facing==='user');
    attach(v,track);
    const name=displayName(p);
    const role = t(roles[p.role] || roles.guest);
    toggle(label,'muted',!!p.audio_muted);
    label.replaceChildren(el('span',name+' · '+(screen?t('Screen|共享屏幕'):role)));
    if (p.hand_raised) label.append(statusIcon('hand','Raised|已举手'));
  }
  const shares = [], incoming = new Map();
  for (const r of remote.values()) if (!r.audio) incoming.set(r.owner+(r.screen?'-screen':''),r.track);
  for (const [id,p] of peers) {
    const source = screen => id===self ? local[screen?'screen':'video'] :
      incoming.get(id+(screen?'-screen':''));
    tile(id,p,p.video_muted?null:source(false));
    // An idle SFU screen slot may exist even when the participant is not sharing.
    const display=source(true);
    if (p.screen_sharing ?? (display && !display.muted))
      shares.push([id+'-screen',p,display,true]);
  }
  if (!self) tile('preview',{display_name:nickname.value,audio_muted:!local.audio},local.video);
  for (const s of shares) tile(...s);
  for (const [id,box] of tiles) if (!keep.has(id)) {
    attach(box.querySelector('video'),null);
    box.remove();
    tiles.delete(id);
  }
  members();
  icon($('leave'),'leave',moderator()?'End|结束':'Leave|离开');
  const count=' ('+peers.size+')';
  $('heading').textContent = drawer==='people'?t('Participants|参会成员')+count:drawer==='exit'?t('Leave meeting?|离开会议？'):t('Chat|聊天');
  icon($('people'),'people','People'+count+'|成员'+count);
  $('topic').textContent = meeting?.title||'Hagency Meeting';
  layout();
}
let previousScreen, pinShare;
function layout() {
  if (page!=='stage') return;
  const stage=$('tiles'), grid=$('grid'), hero=$('hero');
  const owner=local.screen?self:[...peers.values()].find(p=>p.screen_sharing)?.peer_id;
  const screen=tiles.get(owner+'-screen') || query('.screen');
  const focus = screen || tiles.get(speaker) ||
    tiles.get([...peers.keys()].find(id=>id!==self)) || tiles.values().next().value;
  if (screen!==previousScreen) {
    previousScreen=screen;
    pinShare=!!screen;
    viewLabel();
  }
  const spot = (pinShare || !gallery) && tiles.size>1;
  toggle(stage,'spot',spot);
  if (screen) screen.onclick=spot?null:()=>{
    pinShare=true;
    controls();
    layout();
  };
  // Keep media elements mounted across roster and speaking-level updates.
  for (const box of tiles.values()) {
    const active=spot && box===focus;
    const parent=active?hero:grid;
    toggle(box,'focus',active);
    box.style.transform='';
    if (!active) box.style.width='';
    if (box.parentNode!==parent) {
      parent.append(box);
      if (box.children[1].srcObject) play(box.children[1]);
    }
  }
  if (spot) {
    focus.style.width=focus===screen?'':min(hero.clientWidth,hero.clientHeight*16/9)+'px';
    return;
  }
  const n=tiles.size;
  const cols=n<=1 || n===2 && grid.clientWidth<550?1:n<5?2:3;
  const rows=Math.ceil(min(n,9)/cols);
  const w=min((grid.clientWidth-10*(cols-1))/cols,(grid.clientHeight-10*(rows-1))*16/9/rows);
  const width=max(70,floor(w));
  grid.style.gridTemplateColumns='repeat('+cols+','+width+'px)';
  const tail=n%cols;
  if (tail && grid.clientWidth>=width*cols+10*(cols-1)) {
    for (let i=n-tail;i<n;i++) grid.children[i].style.transform=
      'translateX('+((cols-tail)*(width+10)/2)+'px)';
  }
}
if (window.ResizeObserver) new ResizeObserver(layout).observe($('tiles'));
window.addEventListener('resize',layout);
function controls() {
  recordingUI();
  const shield=$('shield');
  icon(shield,'shield');
  shield.hidden=!(location.protocol==='https:' && ws?.url?.startsWith('wss:'));
  shield.title=t('Secure connection|安全连接');
  $('invite').title=t('Copy invitation|复制邀请');
  flipButtons();
  whisper.disabled=!self;
  $('mic').disabled=privateMode;
  icon($('mic'),'mic',micEnabled()?'Mute|静音':'Unmute|解除静音',!micEnabled());
  icon($('cam'),'video',local.video?'Stop video|停止视频':'Start video|开启视频',!local.video);
  icon($('share'),'share',local.screen?'Stop share|停止共享':'Share|共享屏幕');
  icon($('hand'),'hand',raised?'Lower|手放下':'Raise|举手');
  viewLabel();
  for (const [id,on] of Object.entries({whisper:privateMode,share:!!local.screen,hand:raised,people:drawer==='people',chat:drawer==='chat'})) {
    $(id).setAttribute('aria-pressed',on);
  }
}
function viewLabel() {
  const grid=gallery && !pinShare;
  icon($('view'),grid?'speaker':'grid',grid?'Speaker|演讲者':'Gallery|宫格');
}
$('view').onclick = () => {
  gallery=pinShare || !gallery;
  pinShare=false;
  controls();
  layout();
};
$('hand').onclick = () => {
  if (send('raise_hand',{raised:!raised})) {
    raised=!raised;
    controls();
  }
};
function openDrawer(which,force) {
  drawer = drawer===which && !force?null:which;
  query('aside').hidden = !drawer;
  searchBox.hidden=$('list').hidden=drawer!=='people';
  $('exit').hidden=drawer!=='exit';
  $('compose').hidden = historyBox.hidden = drawer!=='chat';
  if (drawer==='chat') {
    chatButton.classList.remove('dot');
    historyBox.scrollTop = historyBox.scrollHeight;
    composer.focus();
  }
  controls();
  render();
}
for (const key of ['people','chat','close']) $(key).onclick = () => openDrawer(key==='close'?null:key);
document.addEventListener('keydown',e=>{ if (e.key==='Escape' && drawer) openDrawer(null); });
function chat(msg) {
  const list = historyBox;
  const line=el('p','',msg.sender_peer_id===self?'mine':'');
  const time=new Date(msg.sent_at_ms??now()).toTimeString().slice(0,5);
  line.append(el('time',time),el('strong',msg.sender_name),'\n'+msg.text);
  list.append(line);
  if (list.childElementCount>300) list.firstChild.remove();
  list.scrollTop = list.scrollHeight;
  if (drawer!=='chat' && msg.sender_peer_id!==self) chatButton.classList.add('dot');
}
$('compose').onsubmit = e => {
  e.preventDefault();
  const text = composer.value.trim();
  if (text && send('chat_message',{text})) composer.value = '';
};
$('copy').onclick = $('invite').onclick = () => {
  const path='/j/'+code;
  const base=canonicalBase || webBase(location.origin,true);
  const supplied=webBase(meeting?.join_url,true);
  const link=supplied.endsWith(path) && (!base || supplied===base+path)
    ? supplied : (base || 'https://meeting.hagency.org')+path;
  const password=enteredPasscode || meeting.passcode;
  const text=[meeting.title,t('Meeting ID: |会议号：')+format(code),link,
    password?t('Passcode: |会议密码：')+password:''].join('\n').trim();
  copy(text,'Invite copied|邀请信息已复制');
};
async function copy(text,label) {
  try {
    if (navigator.clipboard) await navigator.clipboard.writeText(text);
    else {
      const field=el('textarea',text);
      field.style.position='fixed';
      field.style.opacity=0;
      document.body.append(field);
      try {
        field.select();
        if (!document.execCommand('copy')) throw new Error();
      } finally { field.remove(); }
    }
    toast(label);
  } catch { window.prompt(t('Copy|复制'),text); }
}

nickname.value = saved?.n || storage('name') || '';
translate();
// A link may carry a legacy ID. Let preview resolve it, validate hand-entered IDs locally.
if (/^[1-9]\d{8}$/.test(code)) {
  lobby();
  if (!saved) for (const k of kinds) if (!local[k]) getDevice(k);
} else {
  show('entry');
  codeInput.value = code;
  formatCode();
}
})();
