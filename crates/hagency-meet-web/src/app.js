(() => {
'use strict';

const $ = id => document.getElementById(id);
const query = selector => document.querySelector(selector);
function el(tag, text, cls) {
  const n = document.createElement(tag);
  n.textContent = text || '';
  if (cls) n.className = cls;
  return n;
}
const paths = {
  video:'M15 10l6-4v12l-6-4z M4 5h9q2 0 2 2v10q0 2-2 2H4q-2 0-2-2V7q0-2 2-2z',
  mic:'M9 5a3 3 0 0 1 6 0v7a3 3 0 0 1-6 0z M5 10v2a7 7 0 0 0 14 0v-2 M12 19v3',
  flip:'M3 10a9 9 0 0 1 15-4l3 3m0-6v6h-6 M21 14a9 9 0 0 1-15 4l-3-3m0 6v-6h6',
  share:'M8 17H4q-2 0-2-2V5q0-2 2-2h16q2 0 2 2v10q0 2-2 2h-4 M12 21V9m-4 4 4-4 4 4',
  people:'M13 8a4 4 0 1 1-8 0 4 4 0 1 1 8 0 M2 21v-2a4 4 0 0 1 4-4h6a4 4 0 0 1 4 4v2 M17 4q6 4 0 8m2 4q3 1 3 5',
  chat:'M6 19l-3 3V6q0-3 3-3h12q3 0 3 3v10q0 3-3 3z M8 9h8M8 13h5',
  hand:'M6 13V6a2 2 0 0 1 4 0v5-7a2 2 0 0 1 4 0v7-5a2 2 0 0 1 4 0v6-3a2 2 0 0 1 4 0v6c0 8-11 10-15 4l-5-7q-1-4 3-1z',
  copy:'M10 8h10q2 0 2 2v10q0 2-2 2H10q-2 0-2-2V10q0-2 2-2z M4 16q-2 0-2-2V4q0-2 2-2h10q2 0 2 2',
  external:'M15 3h6v6M21 3 10 14M10 4H5q-2 0-2 2v13q0 2 2 2h13q2 0 2-2v-5',
  shield:'M12 2q4 3 8 3v7q0 6-8 10-8-4-8-10V5q4 0 8-3z M9 12l2 2 4-5',
  leave:'M2 2l20 20M9 4V3a1 1 0 0 0-1-1H6M3 3a2 2 0 0 0-1 2c1 9 8 16 17 17a2 2 0 0 0 2-1M22 18v-2a1 1 0 0 0-1-1l-4-1M8 8 7 10a20 20 0 0 0 7 7l2-1',
  micOff:'M9 5a3 3 0 0 1 6 0v5M9 9v3a3 3 0 0 0 5 2M5 10v2a7 7 0 0 0 12 5M19 13v-3M12 19v3M2 2l20 20',
  videoOff:'M10 5h3q2 0 2 2v3l6-4v12l-3-2M15 15v2q0 2-2 2H4q-2 0-2-2V7q0-2 2-2h1M2 2l20 20',
  grid:'M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z',
  speaker:'M2 4h14v16H2zM20 5h2M20 12h2M20 19h2',
  send:'M3 3l19 9-19 9 3-9zM6 12h16',
  close:'M6 6l12 12M6 18 18 6'
};
function storage(key,value) {
  try {
    if (value === undefined) return localStorage.getItem('meet.'+key);
    localStorage.setItem('meet.'+key,value);
  } catch {} // Private browsing can disable storage.
}
let zh = /^zh/i.test(storage('lang') || navigator.language);
const t = pair => pair.split('|')[+zh] || pair.split('|')[0];
function icon(node, key, pair, off=false) {
  // Only constant paths are inserted as markup. User and server text use textContent.
  node.innerHTML = '<svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" width="20" height="20" stroke-linecap="round" stroke-linejoin="round"><path d="'+paths[off?key+'Off':key]+'"/></svg>';
  if (pair) {
    node.append(el('span',t(pair)));
    node.title = t(pair);
    node.setAttribute('aria-label',t(pair));
  }
  node.classList.toggle('off',off);
}
function translate() {
  document.documentElement.lang = zh ? 'zh-CN' : 'en';
  $('lang').textContent = zh ? 'EN' : '中文';
  for (const n of document.querySelectorAll('[data-t],[data-icon]')) {
    if (n.dataset.icon) icon(n,n.dataset.icon,n.dataset.t);
    else n.textContent = t(n.dataset.t);
  }
  $('search').placeholder=t('Search members...|搜索参会成员...');
  $('search').setAttribute('aria-label',$('search').placeholder);
  $('messages').dataset.empty=t('No messages yet|暂无聊天消息，发送消息与参会者交流');
  $('message').placeholder = t('Message everyone|发送给所有人');
  $('message').setAttribute('aria-label',$('message').placeholder);
  for (const k of kinds) {
    $(k).setAttribute('aria-label',t(labels[k]));
    if (!$(k).length) $(k).add(new Option(t(labels[k]),''));
  }
  if (page === 'lobby') { showInfo(); devices(); }
  if (page === 'entry') formatCode();
  if (page === 'notice') notice(reason);
  if (page === 'stage') { controls(); render(); }
}
$('lang').onclick = () => {
  zh = !zh;
  storage('lang',zh?'zh':'en');
  translate();
};
let toastTimer, page, reason;
function toast(pair) {
  $('toast').textContent = t(pair);
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => $('toast').textContent='',4000);
}
function show(id) {
  page = id;
  if (id!=='lobby') attach(query('#preview video'),null);
  for (const n of query('main').children) n.hidden = n.id !== id;
  const live = id === 'stage';
  document.body.classList.toggle('live',live);
  const brand = $('brand');
  (id==='lobby'?$('join'):$(id)).prepend(brand);
  brand.hidden = live;
  (live?query('header'):brand).append($('lang'));
  query('nav').hidden = query('header').hidden = !live;
  window.scrollTo(0,0);
}
const parsed = new URL(location.href);
const hash = new URLSearchParams(location.hash.replace(/^#\??/,''));
const raw = location.pathname.match(/^\/j\/([^/]+)\/?$/)?.[1] ||
  parsed.searchParams.get('code') || hash.get('roomId') || '';
const code = raw.replace(/[- ]/g,'');
let token = parsed.searchParams.get('pwd') || hash.get('pwd');
const format = n => n.replace(/(\d{3})(?=\d)/g,'$1-');
function luhn(n) {
  if (!/^[1-9]\d{8}$/.test(n)) return false;
  let sum = 0;
  for (let i=0;i<9;i++) {
    const v = +n[i] * (i%2 ? 2 : 1);
    sum += v>9 ? v-9 : v;
  }
  return sum%10 === 0;
}
function formatCode() {
  const input = $('code');
  const before = input.value.slice(0,input.selectionStart).replace(/\D/g,'');
  const digits = input.value.replace(/\D/g,'').slice(0,9);
  input.value = format(digits);
  const pos = format(before).length;
  input.setSelectionRange(pos,pos);
  const valid = luhn(digits);
  $('next').disabled = !valid;
  $('hint').classList.toggle('bad',!valid);
  $('hint').textContent = digits.length<9 ? '' :
    t(valid?'✓ Valid ID|✓ 会议号格式正确':'Check the meeting ID|请核对会议号');
}
$('code').oninput = formatCode;
$('entry').onsubmit = e => {
  e.preventDefault();
  const n = $('code').value.replace(/-/g,'');
  if (luhn(n)) location.assign('/j/'+n+($('sim').checked?'?simcam=1':''));
};

const endpoint = '/api/v1/meetings/'+code+'/';
const invitePath = () => code+(token?'?pwd='+encodeURIComponent(token):'');
const network = 'Connection lost. Please try again.|连接中断，请重试';
const locked = 'Meeting locked|会议已锁定';
const ended = 'Meeting ended|会议已结束';
const wait = 'Waiting for the host|正在等候主持人准入';
let meeting, blocked, error='', joining=false, checking=false;
function showInfo() {
  $('number').textContent = $('room').textContent = format(code);
  $('deep').href = 'hagency://meet/'+invitePath();
  $('title').textContent = meeting?.title || 'Hagency Meet';
  $('meta').textContent = meeting ? t('Host · |主持人 · ')+meeting.host_display_name :
    checking?t('Loading meeting…|正在加载会议…'):'';
  const live = meeting?.status==='live';
  $('state').classList.toggle('online',live);
  $('state').textContent = live ? meeting.participant_count+t(' in meeting| 人正在会中') :
    meeting?.status==='scheduled'?t('Upcoming|待开始'):'';
  $('badge').hidden = !token;
  $('pin').disabled = $('password').hidden = !!token || meeting?.has_passcode === false;
  blocked = meeting?.status==='ended' ? ended : meeting?.locked ? locked : '';
  $('error').textContent = t(blocked || error);
  $('refresh').hidden = !(blocked || error) || checking;
  $('enter').disabled = !!blocked || joining;
  $('enter').textContent = t(joining?'Joining…|正在加入…':'Join Meeting|加入会议');
}
async function request(route, body) {
  const controller = new AbortController();
  const timer = setTimeout(()=>controller.abort(),15000);
  try {
    const result = await fetch(endpoint+route,{
      signal:controller.signal, cache:'no-store',
      ...(body && {method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body)})
    });
    const data = await result.json().catch(()=>null);
    if (!result.ok || !data) throw {status:result.status, info:JSON.stringify(data)};
    return data;
  } finally { clearTimeout(timer); }
}
async function refresh(auto=false) {
  if (checking || joining) return;
  checking = true;
  if (!auto && error!==locked) error = '';
  showInfo();
  try {
    const info = await request('preview');
    if (page==='lobby') {
      meeting = info;
      if (error===locked && !meeting.locked) error = '';
    }
  } catch (e) {
    if (!auto) error = e.status===404?'Meeting not found|未找到会议':'Preview unavailable|无法加载会议预览';
  }
  checking = false;
  if (page==='lobby') showInfo();
}
function lobby() {
  started=null;
  show('lobby');
  if (sim.checked && !local.video) getDevice('video');
  devices();
  refresh();
}
$('refresh').onclick = () => refresh();
setInterval(()=>{ if (page==='lobby' && !document.hidden) refresh(true); },20000);
$('join').onsubmit = async e => {
  e.preventDefault();
  if (joining || blocked) return;
  const name = $('name').value.trim();
  if (!name) {
    error = 'Enter your name|请输入昵称';
    showInfo();
    return $('name').focus();
  }
  resume();
  storage('name',name);
  joining = true;
  error = '';
  showInfo();
  try {
    const result = await request('join-guest',{
      display_name:name,
      ...(token?{pwd_token:token}:$('pin').disabled?{}:{passcode:$('pin').value})
    });
    if (page !== 'lobby') return;
    if (result.state !== 'joined' && result.state !== 'waiting') throw result;
    // An unanswered permission prompt must never enable a device after joining.
    for (const k of kinds) if (!local[k]) stop(k);
    connect(result);
  } catch (e) {
    if (e.status===429) error = 'Too many attempts. Try later.|尝试过于频繁，请稍后重试';
    else if (/locked/i.test(e.info)) error = locked;
    else if (/ended/i.test(e.info)) error = ended;
    else if (/not_started/i.test(e.info)) error = 'Meeting has not started|会议尚未开始';
    else if (/banned/i.test(e.info)) error = 'Rejoining is disabled|主持人已禁止再次入会';
    else if (/full/i.test(e.info)) error = 'Meeting is full|会议已满';
    else if (/invalid_code/i.test(e.info)) error = 'Check the meeting ID|请核对会议号';
    else if (e.status===404) error = 'Meeting not found|未找到会议';
    else if ([400,401,403,422].includes(e.status) || /passcode|token|pwd/i.test(e.info)) {
      error = token?'Invitation expired. Enter passcode.|邀请链接失效，请输入会议密码':'Check your name and passcode|请核对昵称和密码';
      token = null;
      history.replaceState(null,'','/j/'+code+(sim.checked?'?simcam=1':''));
      $('pin').value = '';
    } else error = network;
  } finally {
    joining = false;
    if (page==='lobby') showInfo();
  }
};
function notice(pair) {
  reason = pair;
  show('notice');
  icon(query('#notice .symbol'),pair===wait?'people':'leave');
  $('notice').classList.toggle('waiting',pair===wait);
  $('status').textContent = t(pair);
  $('subject').textContent = [meeting?.title,format(code),started && $('clock').textContent].filter(Boolean).join(' · ');
  $('back').textContent = t(pair===wait?'Cancel|取消等候':'Rejoin|重新加入');
}
$('back').onclick = () => {
  if (reason===wait) finish('Left waiting room|已退出等候室');
  else lobby();
};

// Each device has its own acquisition generation, independent permission and fallback.
const kinds = ['audio','video'];
const labels = {audio:'Microphone|麦克风',video:'Camera|摄像头'};
const md = navigator.mediaDevices;
const local = {}, seq = {audio:0,video:0,screen:0}, failed = {};
const unavailable = 'Camera and mic need HTTPS. You can still join.|摄像头和麦克风需要 HTTPS，仍可入会';
const unavailableRTC = 'Media unavailable. Chat is still available.|音视频不可用，仍可聊天';
const screenDenied = 'Screen sharing disabled by host|主持人已禁止共享屏幕';
const retryDevice = 'Device unavailable. Check permissions.|设备不可用，请检查权限';
let ctx, facing='user', canUnmute=true;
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
  if (!ctx) return;
  try {
    const input = ctx.createMediaStreamSource(new MediaStream([track]));
    const analyser = ctx.createAnalyser();
    analyser.fftSize = 512;
    input.connect(analyser);
    const buffer = new Uint8Array(analyser.fftSize);
    meters.set(track,{
      input,
      level() {
        analyser.getByteTimeDomainData(buffer);
        let power = 0;
        for (const v of buffer) power += (v-128)**2;
        return Math.min(1,Math.sqrt(power/buffer.length)/24);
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
    if (e.name==='NotAllowedError' && page==='stage') $('listen').hidden = false;
  });
}
$('listen').onclick = () => {
  resume();
  $('listen').hidden = true;
  for (const n of document.querySelectorAll('audio,video')) if (n.srcObject) play(n);
};
const PALETTE=['#356cb0','#7556a8','#ad4874','#257d75','#b55a30','#b74747',
  '#4a6b83','#515da8','#926b28','#677c32','#287c97','#905587'];
function avatar(node,name) {
  let h=2166136261;
  for (const b of new TextEncoder().encode(name.trim())) h=Math.imul(h^b,16777619)>>>0;
  node.style.background=PALETTE[h%12];
  node.textContent=Array.from(name.trim())[0]?.toUpperCase() || 'H';
}
const sim = $('sim');
sim.checked = parsed.searchParams.get('simcam')==='1';
let frame;
function demoCamera() {
  const canvas=el('canvas');
  canvas.width=320;
  canvas.height=180;
  const g=canvas.getContext('2d');
  const track=canvas.captureStream(15).getVideoTracks()[0];
  function paint() {
    const phase=performance.now()/800;
    const gradient=g.createLinearGradient(0,0,320,180);
    gradient.addColorStop(0,'#102c48');
    gradient.addColorStop(1,'#263069');
    g.fillStyle=gradient;
    g.fillRect(0,0,320,180);
    for (let i=0;i<4;i++) {
      g.fillStyle=['#655fff88','#148eba88','#12cbb888','#0f766e88'][i];
      g.beginPath();
      g.moveTo(0,180);
      for (let x=0;x<=320;x+=2)
        g.lineTo(x,118+11*i+19*Math.sin(x/61+phase+i)+10*Math.cos(x/32-phase));
      g.lineTo(320,180);
      g.fill();
    }
    g.fillStyle='#78eedd';
    g.font='600 12px system-ui';
    g.fillText('Hagency Meet',18,26);
    g.fillStyle='white';
    g.fillText(new Date().toTimeString().slice(0,8),244,26);
    g.font='600 25px system-ui';
    g.fillText($('name').value.trim() || t('Demo camera|虚拟演示画面'),18,83,284);
  }
  paint();
  frame=setInterval(paint,1000/15);
  return track;
}
function preview() {
  const v = query('#preview video');
  v.classList.toggle('mirror',!sim.checked && facing==='user');
  v.hidden = !local.video;
  attach(v,local.video);
  avatar(query('#preview .avatar'),$('name').value);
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
  $('switch').hidden = !md?.getUserMedia || sim.checked;
  $('deviceInfo').textContent = !md?.getUserMedia?t(unavailable):
    missing.length ? missing.join(' / ')+' · '+t(retryDevice) : '';
}
$('name').oninput = preview;
async function devices() {
  preview();
  const list = await md?.enumerateDevices?.().catch(()=>[]) || [];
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
}
function setTrack(k,track) {
  const old = local[k];
  if (k==='video' && old) clearInterval(frame);
  if (k==='screen') {
    if (!track) {
      clearInterval(deck);
      sharing=false;
    }
    $('sharing').hidden=!track;
  }
  if (old) {
    old.onended = null;
    old.stop();
    unmeasure(old);
  }
  local[k] = track;
  if (track) {
    track.onended = () => stop(k);
    if (k==='audio') measure(track);
    if (k==='video') facing = track.getSettings?.().facingMode || facing;
  }
  if (page==='lobby') preview();
  if (page==='stage') {
    if (pc) publish(k);
    updateMedia();
    controls();
    render();
  }
}
function stop(k) {
  ++seq[k];
  setTrack(k,null);
}
async function getDevice(k, flip=false) {
  if (k==='audio' && !canUnmute) return toast('Muted by host|主持人已静音');
  const serial = ++seq[k];
  const id = $(k).value;
  if (flip) {
    facing = facing==='user'?'environment':'user';
    $('video').value = '';
  }
  // iOS may require releasing the old camera before opening its other lens.
  if (local[k]) setTrack(k,null);
  if (k==='video' && sim.checked) {
    try {
      setTrack(k,demoCamera());
    } catch {
      stop(k);
      toast('Demo camera unavailable|虚拟画面不可用');
    }
    return;
  }
  const constraints = id && !flip ? {deviceId:{exact:id}} :
    k==='video' ? {facingMode:{ideal:facing},width:{ideal:1280},height:{ideal:720}} :
    {echoCancellation:true,noiseSuppression:true,autoGainControl:true};
  try {
    const stream = await md.getUserMedia({[k]:constraints});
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
  if (page==='lobby') devices();
}
for (const k of kinds) {
  $(k).onchange = () => getDevice(k);
  $(k+'Off').onclick = $(k==='audio'?'mic':'cam').onclick = () => local[k]?stop(k):getDevice(k);
}
sim.onchange=()=>{
  if (sim.checked) getDevice('video');
  else stop('video');
  devices();
};
$('switch').onclick = $('flip').onclick = () => getDevice('video',true);
// Draw a self-contained presentation. The figures use live participant state.
let deck, sharing=false;
function presentation() {
  const canvas=el('canvas');
  canvas.width=640;
  canvas.height=360;
  const g=canvas.getContext('2d');
  const track=canvas.captureStream(10).getVideoTracks()[0];
  const origin=performance.now();
  function draw() {
    const t=(performance.now()-origin)/1000;
    const slide=Math.floor(t/6)%2;
    const rect=(x,y,w,h,color)=>{
      g.fillStyle=color;
      g.fillRect(x,y,w,h);
    };
    const line=(text,x,y,size,color='#edf5ff')=>{
      g.fillStyle=color;
      g.font='600 '+size+'px system-ui';
      g.fillText(text,x,y);
    };
    const mint='#5eead4', muted='#95a9c4';
    rect(0,0,640,360,'#0b1120');
    line('Hagency Meet · Pure-Rust SFU Screen Share',30,45,23);
    line(slide?'02   /   Live meeting':'01   /   Media routing',30,82,15,mint);
    const online=[...peers.values()];
    const cards=slide?[
      ['Participants',online.length],
      ['Cameras on',online.filter(p=>!p.video_muted).length],
      ['Screens',online.filter(p=>p.screen_sharing).length]
    ]:[['01   ·   Publish','WebRTC'],['02   ·   Relay','Rust SFU'],['03   ·   Receive','Clients']];
    if (!slide) rect(30,173,580,2,'#14b8a6');
    cards.forEach(([label,value],i)=>{
      const x=30+i*202;
      rect(x,118,176,112,i===Math.floor(t/2)%3?'#11403f':'#18263d');
      line(label,x+16,149,14,muted);
      line(value,x+16,198,27);
    });
    const x=75+475*(1-Math.cos(t*Math.PI/6))/2, y=235+20*Math.sin(t*3);
    g.fillStyle='white';
    g.beginPath();
    g.moveTo(x,y);
    for (const [a,b] of [[6,23],[11,14],[21,12]]) g.lineTo(x+a,y+b);
    g.fill();
    line('DEMO    /    '+$('clock').textContent,30,314,14,muted);
    rect(220,307,390,3,'#23344c');
    rect(220,307,390*(t%6)/6,3,mint);
  }
  draw();
  deck=setInterval(draw,100);
  return track;
}
$('stopShare').onclick = () => stop('screen');
$('share').onclick = async () => {
  if (local.screen) return stop('screen');
  if (sharing || !self) return;
  if (meeting?.guest_screen_share_allowed===false && !['host','co_host','member'].includes(peers.get(self)?.role))
    return toast(screenDenied);
  const serial = ++seq.screen;
  sharing=true;
  const demo=sim.checked || !md?.getDisplayMedia;
  try {
    const track=demo ? presentation() :
      (await md.getDisplayMedia({video:{frameRate:15},audio:false})).getVideoTracks()[0];
    if (serial!==seq.screen) return track.stop();
    setTrack('screen',track);
    $('demoLabel').hidden=!demo;
  } catch {
    toast(demo?'Demo slides unavailable|演示文稿不可用':'Screen sharing cancelled|已取消屏幕共享');
  } finally {
    if (serial===seq.screen) sharing=false;
  }
};
md?.addEventListener?.('devicechange',()=>{ if (page==='lobby') devices(); });
document.addEventListener('pointerdown',()=>ctx?.resume().catch(()=>{}));

let ws, pc, heartbeat, authTimeout, self, raised=false, drawer, gallery=true, started;
const peers = new Map(), remote = new Map(), tiles = new Map();
function send(type, fields={}) {
  if (ws?.readyState!==1) return false;
  ws.send(JSON.stringify({type,...fields}));
  return true;
}
function updateMedia() {
  const media = {audio_muted:!local.audio,video_muted:!local.video,screen_sharing:!!local.screen};
  if (peers.has(self)) Object.assign(peers.get(self),media,{hand_raised:raised});
  if (self) send('update_media_state',media);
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
    meeting = result.meeting || meeting;
    started=Date.now();
    $('clock').textContent='00:00';
    show('stage');
    controls();
    render();
  }
  disposeSocket();
  let socket;
  try {
    const url = new URL(result.ws_url || '/api/v1/ws',location.href);
    if (url.protocol==='https:') url.protocol='wss:';
    if (url.protocol==='http:') url.protocol='ws:';
    url.searchParams.delete('ticket');
    socket = ws = new WebSocket(url);
  }
  catch { return finish(network); }
  authTimeout = setTimeout(()=>finish(network),18000);
  socket.onopen = () => {
    send('auth',{session_ticket:ticket});
    if (waiting) clearTimeout(authTimeout);
    heartbeat = setInterval(()=>send('ping',{ts_ms:Date.now()}),25000);
  };
  socket.onclose = () => finish(network);
  socket.onmessage = e => {
    if (socket!==ws) return;
    let msg;
    try { msg = JSON.parse(e.data); } catch { return; }
    switch (msg.type) {
      case 'waiting_guest_arrived':
        if (isHost()) {
          waitingGuests.set(msg.wait_id,msg.display_name);
          members();
        }
        break;
      case 'waiting_room_decision':
        if (!waiting) break;
        if (!msg.admitted) return finish('Host declined your request|主持人拒绝了入会申请');
        return connect({...result,state:'joined',session_ticket:msg.session_ticket});
      case 'welcome':
        clearTimeout(authTimeout);
        meeting = msg.meeting;
        self = msg.self_peer_id;
        for (const p of msg.participants) peers.set(p.peer_id,p);
        if (!peers.has(self)) peers.set(self,result.self_participant || {peer_id:self,display_name:$('name').value});
        if (page!=='stage') show('stage');
        updateMedia();
        controls();
        render();
        if (!pc) startRTC(msg.ice_servers?.length ? msg.ice_servers : result.ice_servers || []);
        break;
      case 'sdp_offer': case 'sdp_answer': case 'ice_candidate':
        if (pc) signal(msg);
        break;
      case 'peer_joined':
        peers.set(msg.participant.peer_id,msg.participant);
        render();
        break;
      case 'peer_left':
        if (msg.peer_id===self) return finish(ended);
        for (const r of remote.values()) if (r.owner===msg.peer_id) forget(r.track);
        peers.delete(msg.peer_id);
        render();
        break;
      case 'peer_media_updated': {
        const p=peers.get(msg.peer_id);
        if (!p) break;
        // The meter samples speaking_level. Keep focused roster buttons mounted between samples.
        const changed=['audio_muted','video_muted','screen_sharing','hand_raised']
          .some(key=>key in msg && p[key]!==msg[key]);
        Object.assign(p,msg);
        if (!changed) break;
        if (msg.peer_id===self && 'hand_raised' in msg) {
          raised = msg.hand_raised;
          controls();
        }
        render();
        break;
      }
      case 'chat_broadcast': chat(msg); break;
      case 'host_control_applied': control(msg.command); break;
      case 'meeting_ended': finish(ended); break;
      case 'error':
        if (!self) return finish('Unable to join. Please try again.|无法入会，请重试');
        if (msg.code==='muted_by_host') {
          canUnmute = false;
          if (local.audio) stop('audio');
          return toast('Muted by host|主持人已静音');
        }
        if (msg.code==='guest_screen_share_disabled') {
          if (local.screen) stop('screen');
          return toast(screenDenied);
        }
        toast('Request failed|请求失败');
    }
  };
}
function control(c) {
  const mine = c.peer_id===self;
  switch (c.action) {
    case 'admit_all_waiting': waitingGuests.clear(); members(); break;
    case 'admit_waiting': case 'reject_waiting':
      waitingGuests.delete(c.wait_id);
      members();
      break;
    case 'mute_all':
      if (isHost()) break;
      canUnmute = c.allow_self_unmute;
      stop('audio');
      break;
    case 'mute_peer': if (mine) stop('audio'); break;
    case 'request_unmute':
      if (mine) {
        canUnmute = true;
        toast('Host asks you to unmute|主持人邀请你解除静音');
      }
      break;
    case 'kick_peer': if (mine) finish('Removed by host|主持人已将你移出会议'); break;
    case 'set_guest_screen_share':
      meeting.guest_screen_share_allowed = c.allowed;
      if (!c.allowed && peers.get(self)?.role==='guest') stop('screen');
      render();
      break;
    case 'set_locked': meeting.locked = c.locked; members(); break;
    case 'set_co_host':
      if (peers.has(c.peer_id)) peers.get(c.peer_id).role=c.is_cohost?'co_host':'member';
      if (mine && !isHost()) {
        waitingGuests.clear();
        if (drawer==='exit') openDrawer(null);
      }
      render();
      break;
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
function finish(pair) {
  notice(pair);
  disposeSocket();
  self = null;
  pc?.close();
  pc = null;
  signal = slots = null;
  for (const k of [...kinds,'screen']) stop(k);
  for (const track of remote.keys()) forget(track);
  ctx?.close().catch(()=>{});
  ctx = null;
  attach(query('#preview video'),null);
  peers.clear();
  waitingGuests.clear();
  $('search').value='';
  members();
  tiles.clear();
  $('grid').replaceChildren();
  $('hero').replaceChildren();
  $('messages').replaceChildren();
  $('message').value = $('pin').value = '';
  $('toast').textContent = '';
  $('chat').classList.remove('dot');
  $('listen').hidden = query('aside').hidden = true;
  drawer = speaker = previousScreen = null;
  pinShare=false;
  gallery=true;
  raised = false;
  canUnmute = true;
}
const leave=()=>finish('You left the meeting|您已离开会议');
$('only').onclick=leave;
$('end').onclick=()=>{ if (isHost()) command('end_meeting_for_all'); };
$('leave').onclick=()=>{
  if (!isHost()) return leave();
  if (peers.size>1) return openDrawer('exit');
  command('end_meeting_for_all');
  finish(ended);
};
window.addEventListener('pagehide',()=>{ if (page!=='entry') finish('Session closed|会话已关闭'); });

// Reserve stable uplink slots so mute, camera flips and sharing only replace tracks.
// The SFU negotiates separate send-only downlinks with peer_id[-screen] as msid.
let slots, signal;
function publish(k) {
  const track=local[k];
  slots[k]?.sender.replaceTrack(track).catch(()=>{
    if (track && track===local[k]) {
      stop(k);
      toast(unavailableRTC);
    }
  });
}
function startRTC(iceServers) {
  let rtc;
  try { rtc = pc = new RTCPeerConnection({iceServers}); }
  catch { return toast(unavailableRTC); }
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
    const mid = slots.screen?.mid;
    const sdp = desc.sdp.replace('a=mid:'+mid+'\r\n','a=mid:'+mid+'\r\na=content:slides\r\n');
    // MediaStream.id is read-only. Advertise the SFU's presentation msid on the wire.
    const id=/^[A-Za-z0-9_.-]+$/.test(self)?self+'-screen':display.id;
    send('sdp_'+desc.type,{sdp:sdp.split(display.id).join(id)});
  }
  rtc.onicecandidate = ({candidate:c}) => {
    if (c && rtc===pc) send('ice_candidate',{
      candidate:c.candidate,sdp_mid:c.sdpMid,sdp_mline_index:c.sdpMLineIndex
    });
  };
  rtc.onconnectionstatechange = () => {
    if (rtc===pc && rtc.connectionState==='failed') {
      toast(unavailableRTC);
      rtc.restartIce?.();
    }
  };
  let slides;
  rtc.ontrack = e => { if (rtc===pc) receive(e,slides); };
  rtc.onnegotiationneeded = () => queue(async () => {
    if (rtc.signalingState!=='stable') return;
    await rtc.setLocalDescription(await rtc.createOffer());
    describe();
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
    while (pending.length) await rtc.addIceCandidate(pending.shift());
  });
  slots = {};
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
}
function preferH264(slot) {
  // Prefer the same constrained-baseline profile as the native clients, retaining VP8.
  try {
    const codecs = RTCRtpSender.getCapabilities('video').codecs;
    const match = c => /H264/i.test(c.mimeType) && /profile-level-id=42e01f/i.test(c.sdpFmtpLine)
      && /packetization-mode=1/.test(c.sdpFmtpLine);
    if (codecs.some(match)) slot.setCodecPreferences(codecs.slice().sort((a,b)=>match(b)-match(a)));
  } catch {} // Some browsers only support their default codec order.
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

let speaker, lastChange=0;
setInterval(()=>{
  if (page==='lobby') query('#meter i').style.width = level(local.audio)*100+'%';
  if (page!=='stage') return;
  const seconds=Math.floor((Date.now()-started)/1000);
  const clock=[Math.floor(seconds/60),seconds%60].map(n=>String(n).padStart(2,'0')).join(':');
  if ($('clock').textContent!==clock) $('clock').textContent=clock;
  let loudest, peak=.09;
  const levels = new Map([[self,level(local.audio)]]);
  for (const r of remote.values()) if (r.audio) levels.set(r.owner,level(r.track));
  for (const [id,p] of peers) {
    const volume = p.audio_muted?0:Math.max(levels.get(id)||0,p.speaking_level||0);
    if (volume>peak) { loudest=id; peak=volume; }
    tiles.get(id)?.classList.toggle('active',volume>.09);
    rows.get(id)?.classList.toggle('speaking',volume>.09);
  }
  if (loudest && loudest!==speaker && Date.now()-lastChange>1000) {
    speaker=loudest;
    lastChange=Date.now();
    if (!gallery) layout();
  }
},120);
function zoom(video) {
  let scale=1, x=0, y=0, last;
  function apply(next,dx=0,dy=0) {
    scale = Math.min(5,Math.max(1,next));
    const bound = (v,w)=>Math.sign(v)*Math.min(Math.abs(v),w*(scale-1)/2);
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
  mark.setAttribute('aria-label',t(label));
  mark.title=t(label);
  return mark;
}
const isHost=()=>['host','co_host'].includes(peers.get(self)?.role);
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
function row(p,name,role) {
  const id=p.peer_id;
  const item=person(p.display_name);
  rows.set(id,item);
  const caption=el('span',name);
  caption.title=name;
  const tags=el('small');
  tags.append(el('b',role));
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
  icons.append(statusIcon('mic',p.audio_muted?'Muted|已静音':'Mic on|麦克风已开启',p.audio_muted),
    statusIcon('video',p.video_muted?'Camera off|视频已关闭':'Camera on|视频已开启',p.video_muted));
  item.append(caption,icons);
  item.classList.toggle('speaking',tiles.get(id)?.classList.contains('active'));
  if (isHost() && id!==self && p.role!=='host' &&
      (p.role!=='co_host'||peers.get(self).role==='host')) {
    const buttons=el('span','','actions');
    const target={peer_id:id};
    buttons.append(p.audio_muted?action('Ask to unmute|邀请开麦','request_unmute',target):
      action('Mute|静音','mute_peer',target),action('Remove|移出','kick_peer',{...target,ban_rejoin:false}));
    item.append(buttons);
  }
  return item;
}
function members() {
  const manage=isHost();
  const count=waitingGuests.size;
  $('people').classList.toggle('dot',manage && count>0);
  rows.clear();
  const bar=$('bar'), waiting=$('waiting'), roster=$('roster');
  bar.hidden=drawer!=='people'||!manage;
  waiting.replaceChildren();
  roster.replaceChildren();
  if (drawer!=='people') return;
  if (manage) {
    const allow=meeting.guest_screen_share_allowed;
    const locked=meeting.locked;
    const share=action(allow?'Disable guest sharing|禁止访客共享':'Allow guest sharing|允许访客共享',
      'set_guest_screen_share',{allowed:!allow});
    share.id='hostShare';
    bar.replaceChildren(action('Mute all|全员静音','mute_all',{allow_self_unmute:true}),
      action(locked?'Locked|已锁定':'Lock|锁定会议','set_locked',{locked:!locked}),share);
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
  const filter=$('search').value.trim().toLowerCase();
  for (const p of peers.values()) {
    const role=roles[p.role]||roles.guest;
    if ((p.display_name+' '+role).toLowerCase().includes(filter))
      roster.append(row(p,displayName(p),t(role)));
  }
  if (!rows.size) roster.textContent=t('No matches|未找到参会成员');
}
const displayName=p=>p.display_name+(p.peer_id===self?t(' (You)|（我）'):'');
$('search').oninput=members;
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
      box.append(el('span','','avatar'),v,el('small'));
      $('grid').append(box);
      tiles.set(id,box);
    }
    const [badge,v,label] = box.children;
    avatar(badge,p.display_name);
    v.hidden = !track || track.muted;
    v.classList.toggle('mirror',!screen && (id===self || !self) && !sim.checked && facing==='user');
    attach(v,track);
    const name=displayName(p);
    const role = t(roles[p.role] || roles.guest);
    label.classList.toggle('muted',!!p.audio_muted);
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
  if (!self) tile('preview',{display_name:$('name').value,audio_muted:!local.audio},local.video);
  for (const s of shares) tile(...s);
  for (const [id,box] of tiles) if (!keep.has(id)) {
    attach(box.querySelector('video'),null);
    box.remove();
    tiles.delete(id);
  }
  members();
  icon($('leave'),'leave',isHost()?'End|结束':'Leave|离开');
  const count=' ('+peers.size+')';
  $('heading').textContent = drawer==='people'?t('Participants|参会成员')+count:drawer==='exit'?t('Leave meeting?|离开会议？'):t('Chat|聊天');
  icon($('people'),'people','People'+count+'|成员'+count);
  $('topic').textContent = meeting?.title||'Hagency Meet';
  layout();
}
let previousScreen, pinShare;
function layout() {
  if (page!=='stage') return;
  const stage=$('tiles'), grid=$('grid'), hero=$('hero');
  const screen=query('.screen');
  const focus = screen || tiles.get(speaker) ||
    tiles.get([...peers.keys()].find(id=>id!==self)) || tiles.values().next().value;
  if (screen!==previousScreen) {
    previousScreen=screen;
    pinShare=!!screen;
    viewLabel();
  }
  const spot = (pinShare || !gallery) && tiles.size>1;
  stage.classList.toggle('spot',spot);
  // Keep media elements mounted across roster and speaking-level updates.
  for (const box of tiles.values()) {
    const active=spot && box===focus;
    const parent=active?hero:grid;
    box.classList.toggle('focus',active);
    box.style.transform='';
    if (!active) box.style.width='';
    if (box.parentNode!==parent) {
      parent.append(box);
      if (box.children[1].srcObject) play(box.children[1]);
    }
  }
  if (spot) {
    focus.style.width=Math.min(hero.clientWidth,hero.clientHeight*16/9)+'px';
    return;
  }
  const n=tiles.size;
  const cols=n<=1 || n===2 && grid.clientWidth<550?1:n<5?2:3;
  const rows=Math.ceil(Math.min(n,9)/cols);
  const w=Math.min((grid.clientWidth-10*(cols-1))/cols,(grid.clientHeight-10*(rows-1))*16/9/rows);
  const width=Math.max(70,Math.floor(w));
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
  const secure=location.protocol==='https:' && ws?.url?.startsWith('wss:');
  icon($('shield'),'shield');
  $('shield').hidden=!secure;
  $('shield').title=t('Secure connection|安全连接');
  $('invite').title=t('Copy invitation|复制邀请');
  $('flip').hidden=sim.checked || !md?.getUserMedia;
  icon($('mic'),'mic',local.audio?'Mute|静音':'Unmute|解除静音',!local.audio);
  icon($('cam'),'video',local.video?'Stop video|停止视频':'Start video|开启视频',!local.video);
  icon($('share'),'share',local.screen?'Stop share|停止共享':'Share|共享屏幕');
  icon($('hand'),'hand',raised?'Lower|手放下':'Raise|举手');
  viewLabel();
  for (const [id,on] of Object.entries({share:!!local.screen,hand:raised,people:drawer==='people',chat:drawer==='chat'})) {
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
function openDrawer(which) {
  drawer = drawer===which?null:which;
  query('aside').hidden = !drawer;
  $('search').hidden=$('list').hidden=drawer!=='people';
  $('exit').hidden=drawer!=='exit';
  $('compose').hidden = $('messages').hidden = drawer!=='chat';
  if (drawer==='chat') {
    $('chat').classList.remove('dot');
    $('messages').scrollTop = $('messages').scrollHeight;
    $('message').focus();
  }
  controls();
  render();
}
for (const key of ['people','chat','close']) $(key).onclick = () => openDrawer(key==='close'?null:key);
document.addEventListener('keydown',e=>{ if (e.key==='Escape' && drawer) openDrawer(null); });
function chat(msg) {
  const list = $('messages');
  const line=el('p','',msg.sender_peer_id===self?'mine':'');
  const time=new Date(msg.sent_at_ms??Date.now()).toTimeString().slice(0,5);
  line.append(el('time',time),el('strong',msg.sender_name),'\n'+msg.text);
  list.append(line);
  if (list.childElementCount>300) list.firstChild.remove();
  list.scrollTop = list.scrollHeight;
  if (drawer!=='chat' && msg.sender_peer_id!==self) $('chat').classList.add('dot');
}
$('compose').onsubmit = e => {
  e.preventDefault();
  const text = $('message').value.trim();
  if (text && send('chat_message',{text})) $('message').value = '';
};
$('copy').onclick = $('invite').onclick = async () => {
  const link = location.origin+'/j/'+invitePath();
  const pin = $('pin').value;
  const text = [meeting?.title || 'Hagency Meet',format(code),link,
    !$('pin').disabled && pin ? t('Passcode |会议密码 ')+pin : ''].join('\n').trim();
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
    toast('Invite copied|邀请信息已复制');
  } catch { window.prompt(t('Copy invitation|复制邀请信息'),text); }
};

$('name').value = storage('name') || '';
translate();
// A link may carry a legacy ID. Let preview resolve it, validate hand-entered IDs locally.
if (/^[1-9]\d{8}$/.test(code)) {
  lobby();
  for (const k of kinds) if (!local[k]) getDevice(k);
} else {
  show('entry');
  $('code').value = code;
  formatCode();
}
})();
