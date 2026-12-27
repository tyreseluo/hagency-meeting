// Optional regression check: node tests/browser.cjs with Playwright and Chromium installed.
// Requests stay inside route handlers. The desktop case uses a second RTCPeerConnection
// for real SDP, ICE and media. The mobile case runs in an insecure context with no capture.
const { chromium } = require('playwright');
const { strict: assert } = require('node:assert');
const { readFileSync } = require('node:fs');
const { join } = require('node:path');
const path = name=>join(__dirname,'../assets/',name);
const html = readFileSync(path('index.html'),'utf8');
const sources=['app.js','styles.css','index.html'].map(f=>readFileSync(join(__dirname,'../src',f),'utf8'));
const hash = require('node:crypto').createHash('sha256').update(sources.join('')).digest('base64url');
assert(readFileSync(path('app.js'),'utf8').split('\n')[0].includes(hash),'Rebuild assets with sh bundle.sh');
const meeting = {live_started_at_ms:5000,server_now_ms:3666000,title:'Engineering weekly',host_display_name:'Anna Lee',participant_count:2,
  has_passcode:true,guest_screen_share_allowed:true,status:'live',locked:false};
const person = {peer_id:'self',display_name:'Guest',audio_muted:false,video_muted:false};
const host = {peer_id:'host',display_name:'Anna Lee',role:'host',audio_muted:false,video_muted:true};
let browser;
// Real Chromium capture tracks behind a deterministic device list. Expose a second
// desktop input on demand and simulate a phone that enumerates only its active lens.
async function cameraChecks(touch) {
  const page=await browser.newPage({hasTouch:touch,isMobile:touch,viewport:touch?{width:390,height:844}:{width:1200,height:800}});
  page.setDefaultTimeout(6000);
  const errors=[];
  page.on('pageerror',e=>errors.push(e));
  await page.addInitScript(()=>{
    const md=navigator.mediaDevices, capture=md.getUserMedia.bind(md);
    window.calls=[];
    window.cameras=1;
    md.enumerateDevices=async()=>['audio','video'].flatMap(k=>
      Array.from({length:k==='audio'?2:cameras},(_,i)=>({kind:k+'input',deviceId:k+i,label:k+i})));
    md.getUserMedia=async constraints=>{
      calls.push(constraints);
      const k=Object.keys(constraints)[0], options=constraints[k];
      const stream=await capture({[k]:true});
      const [track]=stream.getTracks();
      const facingMode=options.facingMode?.ideal;
      track.getSettings=()=>({deviceId:options.deviceId?.ideal||options.deviceId?.exact||k+'0',facingMode});
      if (k==='video') window.camera=track;
      return stream;
    };
  });
  // Step the one-second poll deterministically, including a pending stats request.
  await page.addInitScript(()=>{
    const schedule=window.setInterval;
    window.setInterval=(fn,ms,...args)=>{
      if(ms===1000) window.sample=fn;
      return schedule(fn,ms===1000?60000:ms,...args);
    };
    let i=0,extraLost=0,outgoing=0,feedbackTime=0;
    RTCPeerConnection.prototype.getStats=async()=>{
      if (window.delay) await new Promise(r=>window.release=r);
      const n=++i;
      if (!window.idle && !window.audioOnly) outgoing++;
      if (!window.staleFeedback) feedbackTime=n*1000;
      extraLost+=window.extraLoss||0;
      window.samples=n;
      const stats=new Map([
        ['transport',{type:'transport',selectedCandidatePairId:'pair'}],
        ['pair',{type:'candidate-pair',localCandidateId:'local',currentRoundTripTime:window.rtt===null?undefined:window.rtt??.019}],
        ['local',{protocol:'udp',candidateType:'host'}],
        ['in',{type:'inbound-rtp',id:'in',timestamp:n*1000,bytesReceived:n*262500,jitter:.002,
          packetsLost:n,packetsReceived:n*999,frameWidth:1920,frameHeight:1080,framesPerSecond:30}],
        ['source',{type:'media-source',trackIdentifier:window.presentation?.id}],
        ['out',{type:'outbound-rtp',kind:'video',id:'out',ssrc:101,mediaSourceId:'source',
          timestamp:n*1000,bytesSent:outgoing*225000,packetsSent:outgoing*1000}],
        ['remote',{type:'remote-inbound-rtp',id:'remote',ssrc:101,timestamp:feedbackTime,packetsLost:outgoing*2+extraLost}]
      ]);
      if (window.presentation) {
        // The microphone sends and receives fresh reports even without slides.
        stats.set('mic',{type:'outbound-rtp',kind:'audio',id:'mic',ssrc:202,
          timestamp:n*1000,bytesSent:n*4000,packetsSent:n*50});
        stats.set('micRemote',{type:'remote-inbound-rtp',id:'micRemote',ssrc:202,
          timestamp:n*1000,packetsLost:0});
      }
      if (window.audioOnly) stats.delete('out');
      if (window.audioOnly || window.noFeedback) stats.delete('remote');
      return stats;
    };
  });
  let allowJoin;
  const joining=new Promise(resolve=>allowJoin=resolve);
  const origin='https://cameras.invalid';
  await page.route('**/*',route=>{
    const url=new URL(route.request().url());
    if(url.pathname.startsWith('/assets/'))return route.fulfill({path:path(url.pathname.split('/').pop())});
    if(url.pathname.endsWith('/preview'))return route.fulfill({json:meeting});
    if(url.pathname.endsWith('/join-guest'))return joining.then(()=>route.fulfill({json:{state:'joined',session_ticket:'test',meeting}}));
    return route.fulfill({body:html,contentType:'text/html'});
  });
  await page.routeWebSocket('**/api/v1/ws',ws=>ws.onMessage(raw=>{
    if(JSON.parse(raw).type==='auth')ws.send(JSON.stringify({type:'welcome',meeting,self_peer_id:'self',participants:[person]}));
  }));
  const show=(id,visible=true)=>page.waitForSelector('#'+id,{state:visible?'visible':'hidden'});
  const count=()=>page.evaluate(()=>calls.length);
  const changeCameras=async n=>{
    await page.evaluate(n=>{
      window.cameras=n;
      navigator.mediaDevices.dispatchEvent(new Event('devicechange'));
    },n);
    await page.waitForFunction(n=>document.querySelector('#video').length===n+1,n);
  };
  await page.goto(origin+'/j/839204518');
  await show('preview video');
  await page.waitForSelector('#audioOff[aria-pressed=true]');
  await page.waitForFunction(()=>document.querySelector('#video').value==='video0');
  assert.equal(await page.evaluate(()=>matchMedia('(pointer:coarse)').matches),touch);
  await show('switch',touch);
  if(!touch) {
    await changeCameras(2);
    await show('switch');
  }
  await page.click('#videoOff');
  await page.click('#audioOff');
  await show('switch',false);
  const off=await count();
  await page.evaluate(()=>document.querySelector('#switch').click());
  await page.selectOption('#audio','audio1');
  if(!touch)await page.selectOption('#video','video1');
  assert.equal(await count(),off);
  await show('preview video',false);
  assert.equal(await page.evaluate(()=>document.querySelector('#preview video').srcObject),null);
  await page.click('#audioOff');
  await page.click('#videoOff');
  await show('switch');
  assert.equal(await page.evaluate(()=>calls.at(-2).audio.deviceId.ideal),'audio1');
  if(!touch)assert.equal(await page.evaluate(()=>calls.at(-1).video.deviceId.exact),'video1');
  const flip=async (id,expected)=>{
    await page.evaluate(()=>window.beforeFlip=camera);
    await page.click('#'+id);
    await page.waitForFunction(()=>beforeFlip.readyState==='ended'&&camera!==beforeFlip&&camera.readyState==='live');
    await show(id);
    const requested=await page.evaluate(()=>calls.at(-1).video);
    assert.equal(touch?requested.facingMode.ideal:requested.deviceId.exact,expected);
  };
  await flip('switch',touch?'environment':'video0');
  await page.fill('#name','Tester');
  await page.fill('#pin','023456');
  await page.click('#enter');
  await page.waitForSelector('#enter.busy:disabled');
  assert.match(await page.textContent('#enter'),/Joining/);
  allowJoin();
  await show('flip');
  await show('connecting');
  await show('netPill');
  assert.equal(await page.locator('#netPill i').count(),4);
  await page.click('#netPill');
  await show('netPop');
  assert.match(await page.textContent('#netPop'),/Measuring/);
  await page.evaluate(async()=>{
    window.delay=true;
    const first=sample();
    sample();
    window.delay=false;
    release();
    await first;
  });
  assert.equal(await page.evaluate(()=>samples),1);
  await page.evaluate(()=>sample());
  assert.equal(await page.textContent('#netPill'),'19 ms');
  const net=await page.textContent('#netPop');
  assert.match(net,/Excellent/);
  assert.match(net,/Jitter 2 ms/);
  assert.match(net,/1920×1080 @ 30fps · UDP/);
  assert.match(net,/↑ 0.2% \/ ↓ 0.1%/);
  assert.match(net,/↑ 1.8 Mbps \/ ↓ 2.1 Mbps/);
  for (const [rtt,grade] of [[.3,'Good'],[.5,'Fair'],[1,'Poor']]) {
    await page.evaluate(v=>{window.rtt=v;return sample()},rtt);
    assert((await page.textContent('#netPop')).includes(grade));
  }
  if (touch) {
    await page.setViewportSize({width:320,height:640});
    assert(await page.evaluate(()=>{
      const rect=id=>document.getElementById(id).getBoundingClientRect();
      return rect('room').right<=rect('clock').left && rect('netPop').right<=innerWidth &&
        rect('lang').right<=innerWidth;
    }));
  }
  await page.click('#netPill');
  await show('netPop',false);
  await clarityChecks(page,touch);
  await page.waitForSelector('#tiles video');
  await flip('flip',touch?'user':'video1');
  if(!touch){
    await changeCameras(1);
    await show('flip',false);
    await changeCameras(2);
    await show('flip');
  }
  await page.click('#cam');
  await show('flip',false);
  const stopped=await count();
  await page.evaluate(()=>document.querySelector('#flip').click());
  assert.equal(await count(),stopped);
  assert.equal(await page.evaluate(()=>camera.readyState),'ended');
  await page.click('#leave');
  const before=await page.evaluate(()=>samples);
  await page.evaluate(()=>sample());
  assert.equal(await page.evaluate(()=>samples),before);
  assert.deepEqual(errors,[]);
  await page.close();
  console.log(touch?'Phone lens switching passed':'Desktop camera switching passed');
}
async function clarityChecks(page,touch) {
  await page.evaluate(reject=>{
    window.displayRequests=[];
    window.encodings=[];
    navigator.mediaDevices.getDisplayMedia=async options=>{
      displayRequests.push(options);
      if(reject && options.video!==true) throw new DOMException('Unsupported','OverconstrainedError');
      const canvas=document.createElement('canvas');
      canvas.width=2560;
      canvas.height=1440;
      const stream=canvas.captureStream(1);
      canvas.getContext('2d').fillRect(0,0,50,50);
      window.presentation=stream.getVideoTracks()[0];
      if (reject) {
        // An ultrawide capture that ignores fallback constraints must still
        // be downscaled by width even at a modest height.
        presentation.applyConstraints=async constraints=>{
          window.fallbackConstraints=constraints;
          throw new DOMException('Unsupported','OverconstrainedError');
        };
        presentation.getSettings=()=>({width:5120,height:1440});
      }
      return stream;
    };
    const original=RTCRtpSender.prototype.setParameters;
    window.hdAttempts=0;
    RTCRtpSender.prototype.setParameters=async function(params) {
      if (this.track!==window.presentation) return original.call(this,params);
      const encoding={...params.encodings[0],preference:params.degradationPreference};
      if (encoding.maxBitrate===2200000 && window.rejectHd) {
        hdAttempts++;
        throw new DOMException('Not available','NotSupportedError');
      }
      await original.call(this,params);
      if (window.deferTune) {
        window.deferTune=false;
        await new Promise(resolve=>window.releaseTune=resolve);
      }
      encodings.push(encoding);
    };
  },touch);
  await page.click('#share');
  await page.waitForSelector('#sharing');
  await page.waitForSelector('.spot #grid .tile');
  const requests=await page.evaluate(()=>displayRequests);
  assert.equal(requests.length,touch?2:1);
  assert.deepEqual(requests[0].video,{cursor:'always',width:{ideal:2560,max:2560},height:{ideal:1440,max:1600},frameRate:{ideal:60,max:60}});
  if(touch) {
    assert.deepEqual(requests[1],{video:true,audio:false});
    assert.deepEqual(await page.evaluate(()=>fallbackConstraints),{width:{max:2560},height:{max:1600},frameRate:{max:60}});
  }
  assert(await page.evaluate(()=>{
    const r=document.querySelector('.spot #grid .tile').getBoundingClientRect();
    const bar=document.querySelector('#sharing');
    return Math.abs(r.width/r.height-16/9)<.02 && bar.scrollWidth<=bar.clientWidth;
  }));
  const check=async(label,bitrate,fps,scale)=>{
    await page.waitForFunction(([b,l])=>encodings.at(-1)?.maxBitrate===b &&
      document.querySelector('#shareTier').textContent===l,[bitrate,label]);
    const actual=await page.evaluate(()=>encodings.at(-1));
    assert.equal(actual.maxFramerate,fps);
    assert.equal(actual.preference,'balanced');
    assert(Math.abs(actual.scaleResolutionDownBy-scale*(touch?2:1))<.001,JSON.stringify(actual));
  };
  const ultra=()=>check('1440p60',12000000,60,1);
  const fhd=()=>check('1080p60',6000000,60,4/3);
  const hd=()=>check('720p30',2200000,30,2);
  const step=(rtt,count,extra=0)=>page.evaluate(async ([value,n,loss])=>{
    window.rtt=value;
    window.extraLoss=loss;
    for(let i=0;i<n;i++)await sample();
  },[rtt,count,extra]);
  await ultra();
  await step(.12,1);
  await ultra();
  await step(.12,1);
  await fhd();
  await step(null,2,40);
  await hd();
  await page.evaluate(()=>window.audioOnly=true);
  await step(.02,8);
  await hd();
  await page.evaluate(()=>window.audioOnly=false);
  await step(.11,1); // Rebuild the screen baseline after the RTP rows return.
  await step(.11,5);
  await hd();
  await step(.11,1);
  await fhd();
  // Neither 50 audio packets/s at 20 ms RTT nor sending screen packets
  // without a matching fresh receiver report justifies a promotion.
  await page.evaluate(()=>window.audioOnly=true);
  await step(.02,8);
  await fhd();
  await page.evaluate(()=>{window.audioOnly=false;window.noFeedback=true;});
  await step(.02,8);
  await fhd();
  await page.evaluate(()=>{window.noFeedback=false;window.staleFeedback=true;});
  await step(.02,8);
  await fhd();
  await page.evaluate(()=>window.staleFeedback=false);
  await page.evaluate(()=>window.idle=true);
  await step(.05,8);
  await fhd();
  await page.evaluate(()=>window.idle=false);
  await step(.05,5);
  await fhd();
  await step(.05,1);
  await ultra();
  // Same track and tier, but the captured window expands and shrinks.
  const resize=async(width,height,scale)=>{
    const previous=await page.evaluate(([width,height])=>{
      presentation.getSettings=()=>({width,height});
      return encodings.length;
    },[width,height]);
    await step(.02,1);
    await page.waitForFunction(n=>encodings.length>n,previous);
    assert.equal(await page.evaluate(()=>encodings.at(-1).scaleResolutionDownBy),scale);
    await step(.02,2);
    assert.equal(await page.evaluate(()=>encodings.length),previous+1);
  };
  await resize(1280,720,1);
  await resize(5120,1440,2);
  if (!touch) await resize(2560,1440,1);
  await step(.2,2);
  await hd();
  await page.selectOption('#shareQuality','ultra');
  await step(.24,4);
  await ultra();
  await page.selectOption('#shareQuality','fhd');
  await fhd();
  await page.selectOption('#shareQuality','hd');
  await step(.03,7);
  await hd();
  await page.selectOption('#shareQuality','auto');
  await step(.03,6);
  await ultra();
  await page.evaluate(()=>window.rejectHd=true);
  await page.selectOption('#shareQuality','hd');
  await page.waitForFunction(()=>hdAttempts===1);
  await ultra();
  for(const [ticks,attempts] of [[1,2],[1,2],[1,3],[4,4],[8,5],[20,5]]) {
    await step(.03,ticks);
    assert.equal(await page.evaluate(()=>hdAttempts),attempts);
    await ultra();
  }
  // A new request after exhaustion gets a fresh retry budget.
  await page.selectOption('#shareQuality','fhd');
  await fhd();
  await page.selectOption('#shareQuality','hd');
  await page.waitForFunction(()=>hdAttempts===6);
  await page.evaluate(()=>window.rejectHd=false);
  await step(.03,1);
  await hd();
  assert.equal(await page.evaluate(()=>displayRequests.length),requests.length);

  // An old sender completing after replacement cannot overwrite the badge.
  await page.evaluate(()=>window.deferTune=true);
  await page.selectOption('#shareQuality','ultra');
  await page.waitForFunction(()=>window.releaseTune);
  await page.click('#stopShare');
  await page.evaluate(()=>window.rejectHd=true);
  await page.click('#share');
  await page.waitForSelector('#sharing');
  await page.selectOption('#shareQuality','hd');
  await page.evaluate(()=>releaseTune());
  await page.waitForFunction(()=>hdAttempts>=7);
  assert.match(await page.textContent('#shareTier'),/^Source /);
  await page.click('#stopShare');
  await page.waitForSelector('#sharing',{state:'hidden'});
  console.log((touch?'Phone':'Desktop')+' filmstrip and adaptive clarity passed');
}

// Exercise a real navigation, a new peer connection and a new WebSocket after reload.
async function refreshChecks() {
  const page=await browser.newPage({viewport:{width:390,height:844},hasTouch:true,isMobile:true});
  page.setDefaultTimeout(6000);
  const errors=[],events=[],requests=[];
  page.on('pageerror',e=>errors.push(e));
  await page.addInitScript(()=>{
    const md=navigator.mediaDevices, capture=md.getUserMedia.bind(md);
    window.calls=[];
    md.getUserMedia=async constraints=>{
      if (constraints.audio) {
        calls.push(constraints.audio);
        if (window.failOnce) {
          window.failOnce=false;
          throw new DOMException('Busy','NotReadableError');
        }
      }
      const result=await capture(constraints);
      if (constraints.audio) window.micTrack=result.getAudioTracks()[0];
      return result;
    };
    const add=RTCPeerConnection.prototype.addTransceiver;
    RTCPeerConnection.prototype.addTransceiver=function(track,options) {
      const slot=add.call(this,track,options);
      if ((track.kind||track)==='audio') window.sender=slot.sender;
      return slot;
    };
    const schedule=window.setTimeout;
    window.stopTimers=0;
    window.setTimeout=(fn,ms,...args)=>{
      if (ms===150) window.stopTimers++;
      return schedule(fn,ms,...args);
    };
    window.closedAndMuted=()=>!window.speech && !sender.track?.enabled &&
      document.querySelector('#private').hidden && !document.querySelector('#mic').disabled &&
      document.querySelector('#whisper').getAttribute('aria-pressed')==='false';
    window.HAGENCY_PERSONAL_AGENTS=['Claude',' WorkBuddy ',null,'',42,'Claude'];
    window.SpeechRecognition=class {
      start(){window.speech=this}
      abort(){window.speech=null}
    };
    window.addEventListener('hagency-whisper',({detail})=>{
      window.inbox=[detail.agents,detail.text];
      if (detail.text.startsWith('private')) detail.answer('Private response');
    });
  });
  let socket,expired=0,release;
  const gate=new Promise(r=>release=r);
  const event=msg=>socket.send(JSON.stringify(msg));
  const stored=()=>page.evaluate(()=>JSON.parse(sessionStorage.getItem('hm_s_839204518')));
  await page.routeWebSocket('**/api/v1/ws',ws=>{
    socket=ws;
    ws.onMessage(data=>{
      const m=JSON.parse(data);
      events.push(m);
      if(m.type==='auth')event({type:'welcome',meeting,self_peer_id:'self',participants:[person,host]});
    });
  });
  await page.route('**/*',async route=>{
    const req=route.request(), pathname=new URL(req.url()).pathname;
    if(pathname.startsWith('/assets/'))return route.fulfill({path:path(pathname.split('/').pop())});
    if(pathname.endsWith('/preview'))return route.fulfill({json:meeting});
    if(req.method()==='POST'){
      requests.push([pathname,req.postDataJSON()]);
      const resume=pathname.endsWith('/guest-join');
      if(resume)await gate;
      if(expired)return route.fulfill({status:expired,json:{error:'expired'}});
      return route.fulfill({json:{state:'joined',session_ticket:resume?'next':'ticket',meeting}});
    }
    return route.fulfill({body:html,contentType:'text/html'});
  });
  await page.goto('https://refresh.invalid/j/839204518?simcam=1');
  await page.waitForSelector('#audioOff[aria-pressed=true]');
  await page.waitForSelector('#preview video');
  await page.fill('#name','Pat');
  await page.fill('#pin','013579');
  await page.click('#enter');
  await page.waitForFunction(()=>window.sender?.track?.enabled);
  const processing={echoCancellation:true,noiseSuppression:true,autoGainControl:true};
  assert.deepEqual(await page.evaluate(()=>calls[0]),processing);
  await page.waitForFunction(()=>document.querySelector('#audio').value);
  // An OS interruption ends the hardware track without a user mute action.
  await page.evaluate(()=>{
    window.failOnce=true;
    window.previous=micTrack;
    previous.stop();
    window.dispatchEvent(new Event('focus'));
  });
  await page.waitForFunction(()=>sender.track===micTrack&&micTrack!==previous&&micTrack.enabled);
  const attempts=await page.evaluate(()=>calls);
  assert.equal(attempts.length,3);
  assert(attempts[1].deviceId.ideal);
  assert.deepEqual(attempts[1],{...processing,deviceId:attempts[1].deviceId});
  assert.deepEqual(attempts[2],processing);
  await page.evaluate(()=>{micTrack.stop();micTrack.dispatchEvent(new Event('ended'))});
  await page.waitForFunction(()=>calls.length===4&&sender.track===micTrack&&micTrack.readyState==='live');
  // No selected recipients. Even repeated attempts must leave capture alone.
  for (let i=0;i<2;i++) {
    await page.click('#whisper');
    assert(await page.isVisible('#agents[open] input'));
    assert(!await page.isVisible('#private'));
    assert(await page.evaluate(()=>sender.track.enabled && !window.speech));
    assert.match(await page.textContent('#toast'),/Select an Agent first|请先勾选随行 Agent/);
  }
  const bots=['Claude','WorkBuddy'];
  assert.equal(await page.locator('#agents input').count(),bots.length);
  for(const name of bots)await page.check('#agents input[value="'+name+'"]');
  await page.click('#close');
  const badge=page.locator('.tile b').first();
  assert.equal(await badge.textContent(),'✦ 2 Agent');
  assert.equal(await badge.getAttribute('title'),'Claude, WorkBuddy');
  assert(await badge.evaluate(b=>{
    const tile=b.parentNode.getBoundingClientRect(),r=b.getBoundingClientRect();
    return tile.right-r.right<=10 && tile.bottom-r.bottom<=10;
  }));
  event({type:'peer_agents_updated',peer_id:'host',personal_agent_count:2,personal_agents:bots});
  await page.waitForSelector('.tile:last-child b:visible');
  assert.equal(await page.locator('.tile b:visible').count(),2);
  await page.click('#view');
  await page.waitForSelector('.spot #grid b:visible');
  event({type:'peer_agents_updated',peer_id:'host',personal_agent_count:0,personal_agents:[]});
  await page.waitForSelector('#hero b',{state:'hidden'});
  assert.deepEqual(await stored(),{t:'ticket',n:'Pat',m:true,v:true,a:bots});
  await page.reload();
  await page.waitForSelector('#enter.busy');
  assert.match(await page.textContent('#enter'),/Rejoining/);
  assert(!await page.isVisible('#pin'));
  release();
  await page.waitForFunction(()=>window.sender?.track?.enabled);
  await page.waitForSelector('.tile b:visible');
  await page.waitForFunction(()=>document.querySelector('#tiles video')?.videoWidth===320);
  assert.deepEqual(requests,[
    ['/api/v1/meetings/839204518/join-guest',{display_name:'Pat',passcode:'013579'}],
    ['/api/v1/meetings/839204518/guest-join',{display_name:'Pat',resume_ticket:'ticket'}]
  ]);
  assert.equal(page.url(),'https://refresh.invalid/j/839204518?simcam=1');
  assert.deepEqual(await stored(),{t:'next',n:'Pat',m:true,v:true,a:bots});
  assert.deepEqual(events.filter(m=>m.type==='update_personal_agents').at(-1).agents,bots);
  await page.click('#whisper');
  assert(await page.isVisible('#private'));
  assert(await page.isDisabled('#mic'));
  assert(!await page.evaluate(()=>sender.track.enabled));
  assert.equal((await stored()).m,false);
  await page.fill('#instruction','private instruction');
  await page.press('#instruction','Enter');
  assert.deepEqual(await page.evaluate(()=>inbox),[bots,'private instruction']);
  assert.match(await page.textContent('#reply'),/Private response/);
  await page.evaluate(()=>speech.onresult({results:[[{transcript:'private voice'}]],resultIndex:0}));
  assert.deepEqual(await page.evaluate(()=>inbox),[bots,'private voice']);
  assert(!events.some(m=>m.type==='chat_message'||JSON.stringify(m).includes('private')));
  assert.equal(events.filter(m=>m.type==='update_media_state').at(-1).audio_muted,true);
  const [delayed,timers]=await page.evaluate(async()=>{
    const start=performance.now();
    window.stopTimers=0;
    document.querySelector('#whisper').click();
    document.querySelector('#whisper').click();
    const stops=window.stopTimers;
    while(!sender.track.enabled && performance.now()-start<1500) await new Promise(requestAnimationFrame);
    return [performance.now()-start,stops];
  });
  assert.equal(timers,1);
  assert(delayed>=149&&delayed<1500);
  assert.equal((await stored()).m,true);

  // A disabled but still attached track must not be re-enabled by a normal stop.
  // Inspect every routed media update, not only the final mute state.
  function assertMutedSince(start,scenario) {
    const updates=events.slice(start).filter(m=>m.type==='update_media_state');
    assert(updates.length>0 && updates.every(m=>m.audio_muted===true),scenario);
  }
  await page.evaluate(()=>{ sender.track.enabled=false; });
  const beforeMuted=events.length;
  await page.click('#whisper');
  await page.waitForSelector('#private');
  await page.click('#whisper');
  await page.waitForSelector('#private',{state:'hidden'});
  assert(await page.evaluate(()=>closedAndMuted() && sender.track.enabled===false));
  assertMutedSince(beforeMuted,'disabled public track');
  assert.equal((await stored()).m,false);
  await page.click('#mic');
  await page.waitForFunction(()=>sender.track===null);

  // Exercise both removal sources, with and without an outstanding stop timer.
  // Start each case with a live public track to prove the forced stop overrides it.
  for (const fromHost of [false,true]) for (const duringTail of [false,true]) {
    const scenario=(fromHost?'host':'local')+(duringTail?' during tail':' during speech');
    await page.click('#mic');
    await page.waitForFunction(()=>sender.track?.enabled);
    await page.click('#whisper');
    assert(await page.evaluate(()=>!!window.speech && !sender.track.enabled),scenario);
    const beforeRemoval=events.length;
    const priorUpdates=events.filter(m=>m.type==='update_personal_agents').length;
    assert(await page.evaluate(({fromHost,duringTail})=>{
      const [first,last]=document.querySelectorAll('#agents input');
      if (!fromHost) first.click();
      if (!window.speech || sender.track.enabled) return false;
      if (duringTail) document.querySelector('#whisper').click();
      if (fromHost) return !sender.track.enabled;
      last.click();
      return closedAndMuted();
    },{fromHost,duringTail}),scenario);
    if (fromHost) {
      event({type:'peer_agents_updated',peer_id:'self',personal_agent_count:0,personal_agents:[]});
      await page.waitForFunction(()=>document.querySelector('#private').hidden);
    }
    assert(await page.evaluate(()=>closedAndMuted()),scenario);
    assert.equal((await stored()).m,false);
    assertMutedSince(beforeRemoval,scenario);
    await page.waitForTimeout(200);
    assert(await page.evaluate(()=>closedAndMuted() && sender.track===null),scenario);
    assertMutedSince(beforeRemoval,scenario);
    assert.deepEqual((await stored()).a,[]);
    assert.equal((await stored()).m,false);
    if (fromHost) assert.equal(events.filter(m=>m.type==='update_personal_agents').length,priorUpdates);
    event({type:'peer_agents_updated',peer_id:'self',personal_agent_count:2,personal_agents:bots});
    await page.waitForFunction(()=>document.querySelectorAll('#agents input:checked').length===2);
    assert(await page.evaluate(()=>closedAndMuted()),scenario);
  }
  await page.click('#mic');
  await page.waitForFunction(()=>sender.track?.enabled);
  await page.click('#whisper');
  event({type:'host_control_applied',command:{action:'mute_peer',peer_id:'self'}});
  await page.waitForFunction(()=>sender.track===null);
  await page.click('#whisper');
  await page.waitForSelector('#private',{state:'hidden'});
  assert.equal(await page.evaluate(()=>sender.track),null);
  await page.click('#cam');
  await page.reload();
  await page.waitForSelector('.tile b:visible');
  assert.equal(await page.evaluate(()=>calls.length),0);
  assert(!await page.isVisible('#tiles video'));
  assert.deepEqual(await stored(),{t:'next',n:'Pat',m:false,v:false,a:bots});
  // Text-only without speech support, no external reply and no public mic to restore.
  await page.evaluate(()=>window.SpeechRecognition=window.webkitSpeechRecognition=undefined);
  await page.click('#whisper');
  await page.fill('#instruction','List attendees');
  await page.press('#instruction','Enter');
  assert.match(await page.textContent('#reply'),/Anna Lee/);
  assert(!events.some(m=>JSON.stringify(m).includes('List attendees')));
  await page.click('#whisper');
  await page.waitForSelector('#private',{state:'hidden'});
  assert.equal(await page.evaluate(()=>calls.length),0);
  await page.click('#leave');
  assert.equal(await stored(),null);
  for(const type of ['meeting_ended','kicked']){
    await page.evaluate(()=>sessionStorage.setItem('hm_s_839204518',JSON.stringify({n:'Pat',t:'live'})));
    await page.reload();
    await page.waitForSelector('#whisper:enabled');
    event({type});
    await page.waitForSelector('#notice');
    assert.equal(await stored(),null);
  }
  for(expired of [401,403,404]){
    await page.evaluate(()=>sessionStorage.setItem('hm_s_839204518',JSON.stringify({n:'Pat',t:'expired'})));
    await page.reload();
    await page.waitForSelector('#pin');
    assert.equal(await stored(),null);
    assert.equal(await page.inputValue('#pin'),'');
    assert(await page.isEnabled('#enter'));
  }
  assert.deepEqual(errors,[]);
  await page.close();
  console.log('Refresh, mic recovery, agents and Whisper passed');
}
(async()=>{
  browser = await chromium.launch({executablePath:process.env.CHROME_PATH,args:[
    '--use-fake-device-for-media-stream','--use-fake-ui-for-media-stream','--auto-select-desktop-capture-source=Entire screen']});
  await refreshChecks();
  for (const touch of [false,true]) await cameraChecks(touch);
  for (const mobile of [false,true]) {
    const viewport = mobile?{width:360,height:780}:{width:1300,height:800};
    const page = await browser.newPage({viewport,isMobile:mobile,hasTouch:mobile,locale:mobile?'zh-CN':'en-US'});
    page.setDefaultTimeout(10000);
    const errors=[], events=[], requests=[];
    if (!mobile) await page.addInitScript(()=>{
      const set=RTCRtpSender.prototype.setParameters;
      window.cameraPrefs=[];
      RTCRtpSender.prototype.setParameters=async function(p){
        await set.call(this,p);
        cameraPrefs.push(p);
      };
      window.hints=[];
      for (const key of ['jitterBufferTarget','playoutDelayHint']) {
        Object.defineProperty(RTCRtpReceiver.prototype,key,{configurable:true,set(value){
          hints.push([this.track.kind,key,value]);
          if(key==='jitterBufferTarget') throw Error('Unsupported receiver hint');
        }});
      }
    });
    let offline=false,sock,participants=[person,host];
    const event = msg=>sock.send(JSON.stringify(msg));
    page.on('pageerror',e=>{console.error(e);errors.push(e)});
    const origin = mobile?'http://192.0.2.1:8090':'https://meet.invalid';
    const ws_url=origin.replace('http','ws')+'/api/v1/ws';
    await page.route('**/*',route=>{
      const req=route.request();
      const url=new URL(req.url());
      if (url.pathname.startsWith('/assets/')) return route.fulfill({path:path(url.pathname.split('/').pop())});
      if (url.pathname.endsWith('/preview')) return offline?route.abort():route.fulfill({json:meeting});
      if (url.pathname.endsWith('/join-guest')) {
        const data=req.postDataJSON();
        requests.push(data);
        assert(!('pwd_token' in data));
        return route.fulfill({json:mobile?{state:'waiting',wait_ticket:'wait',ws_url}:
          {state:'joined',session_ticket:'session',self_participant:person,meeting,ice_servers:[],ws_url}});
      }
      return route.fulfill({body:html,contentType:'text/html'});
    });
    await page.routeWebSocket('**/api/v1/ws',s=>{
      sock=s;
      s.onMessage(data=>{
        const m=JSON.parse(data);
        events.push(m);
        if (m.type==='auth' && m.session_ticket==='session')
          event({type:'welcome',self_peer_id:'self',meeting,ice_servers:[],participants});
      });
    });
    const click = s=>page.locator('#'+s).click();
    const fill = (s,v)=>page.locator('#'+s).fill(v);
    const check = async (s,visible=true)=>page.waitForSelector('#'+s,{state:visible?'visible':'hidden'});
    const expectEvent = async (type,where=()=>true)=>{
      for (let i=0;i<80;i++) {
        const m=events.find(m=>m.type===type && where(m));
        if (m) return m;
        await page.waitForTimeout(50);
      }
      throw Error('Missing '+type+' in '+JSON.stringify(events.map(m=>m.type)));
    };
    const size = async label=>{
      const info = await page.evaluate(()=>[document.documentElement.scrollWidth,innerWidth,document.documentElement.scrollHeight,innerHeight]);
      assert(info[0]<=info[1],label+' overflow: '+info);
    };
    await page.goto(origin);
    await check('entry');
    await fill('code','839204517');
    assert(await page.isDisabled('#next'));
    await fill('code','839204518');
    assert.equal(await page.inputValue('#code'),'839-204-518');
    assert(await page.isEnabled('#next'));
    await size('entry');
    await click('next');
    await check('lobby');
    await check('pin');
    assert.equal(await page.title(),'Hagency Meeting');
    assert.equal((await page.textContent('#brand a')).trim(),'Hagency Meeting');
    // Expose only the lobby poll callback so the retry tests don't sleep for 10s.
    await page.addInitScript(()=>{
      if (!location.search.includes('code=')) return;
      const schedule=window.setInterval;
      window.setInterval=(fn,ms,...args)=>{
        if(ms===10000) window.pollLobby=fn;
        return schedule(fn,ms,...args);
      };
    });
    meeting.locked=true;
    await page.goto(origin+'/?code=839-204-518&demo=1');
    await check('demo');
    await check('error');
    assert(await page.isDisabled('#enter'));
    await check('refresh',false);
    assert.equal(await page.textContent('#meta'),'');
    assert(!(await page.innerText('#lobby')).includes(meeting.host_display_name));
    meeting.locked=false;
    meeting.participant_count=7;
    await page.evaluate(()=>window.pollLobby());
    await page.waitForFunction(()=>document.querySelector('#state').textContent.startsWith('7 '));
    await check('refresh',false);
    await check('error',false);
    offline=true;
    await page.evaluate(()=>window.pollLobby());
    await check('refresh');
    offline=false;
    meeting.participant_count=2;
    await click('refresh');
    await check('refresh',false);
    await check('error',false);
    assert(await page.isEnabled('#enter'));
    await page.goto(origin+(mobile?'/room/?lang=zh#?roomId=839204518&pwd=bad':'/j/839-204-518?pwd=good%26more&lang=en'));
    await check('pin');
    assert(!page.url().includes('pwd'));
    assert(page.url().includes('lang='));
    assert.equal(await page.getAttribute('#deep','href'),'hagency://meet/839204518');
    const style=(selector,property)=>page.locator(selector).first().evaluate((el,p)=>getComputedStyle(el)[p],property);
    await fill('name',' 李雷 🌟 ');
    assert.equal(await style('#preview .avatar','backgroundColor'),'rgb(103, 124, 50)');
    await fill('name','Guest');
    assert.equal(await style('#preview .avatar','backgroundColor'),'rgb(37, 125, 117)');
    assert.equal(await style('#enter','backgroundColor'),'rgb(9, 97, 111)');
    assert.equal(await style('#lobby','borderRadius'),'8px');
    assert.equal(await style('#name','borderRadius'),'6px');
    if (!mobile) {
      await page.waitForFunction(()=>document.querySelector('#preview video').videoWidth>0);
      await page.waitForFunction(()=>document.querySelector('#audio').options.length>1);
    }
    await size('lobby');
    await check('demo',false);
    const lang=()=>page.locator('html').getAttribute('lang');
    assert.equal(await lang(),mobile?'zh-CN':'en');
    await click('lang');
    assert.equal(await lang(),mobile?'en':'zh-CN');
    await click('lang');
    await click('enter');
    await check('error');
    await check('refresh',false);
    assert.equal(await page.textContent('#error'),mobile?'请输入 6 位入会密码':'Enter the 6-digit passcode');
    assert(await page.locator('#pin').evaluate(e=>e===document.activeElement));
    await fill('pin','12345x');
    await click('enter');
    assert.equal(requests.length,0);
    await fill('pin','023456');
    await click('enter');
    if (mobile) {
      await check('notice');
      await expectEvent('auth',m=>m.session_ticket==='wait');
      event({type:'waiting_room_decision',admitted:true,session_ticket:'session'});
    }
    await check('stage');
    await expectEvent('auth',m=>m.session_ticket==='session');
    const state=await expectEvent('update_media_state');
    assert.deepEqual(requests,[{display_name:'Guest',passcode:'023456'}]);
    assert.equal(state.video_muted,mobile);
    assert.equal(state.audio_muted,mobile);
    await size('stage');
    for (const id of ['whisper','agents','private']) assert(await page.evaluate(id=>document.getElementById(id).hidden,id));
    assert(!events.some(m=>m.type==='update_personal_agents'));
    await check('connecting');
    await click('netPill');
    await check('netPop');
    assert.match(await page.textContent('#netPop'),mobile?/网络/:/Network/);
    await click('netPill');
    await check('netPop',false);
    assert.deepEqual(await page.locator('nav button').evaluateAll(buttons=>buttons.map(b=>b.id)),
      ['mic','whisper','cam','share','record','hand','copy','people','chat','leave']);
    assert.equal(await style('nav','borderRadius'),'10px');
    assert.equal(await style('body','backgroundColor'),'rgb(16, 23, 34)');
    const gallery = async (count,columns)=>{
      await page.waitForFunction(n=>document.querySelectorAll('#grid .tile').length===n,count);
      const boxes=await page.locator('#grid .tile').evaluateAll(tiles=>tiles.map(t=>t.getBoundingClientRect()));
      assert.equal(boxes.filter(b=>b.top===boxes[0].top).length,columns);
      for (const b of boxes) assert(Math.abs(b.width/b.height-16/9)<0.01);
    };
    await gallery(2,mobile?1:2);
    assert.equal(await page.isVisible('#shield'),!mobile);
    assert.match(await page.textContent('#clock'),/^01:01:0[1-9]$/);
    if (!mobile) {
      await page.evaluate(()=>Object.defineProperty(navigator,'clipboard',{value:{writeText:async text=>window.copied=text}}));
      await click('copy');
      await check('toast');
      assert.equal(await page.textContent('#toast'),'Invite copied');
      await click('invite');
      assert.equal(await page.evaluate(()=>window.copied),'Engineering weekly\nMeeting ID: 839-204-518\n'+origin+'/j/839204518\nPasscode: 023456');
    }
    if (!mobile) {
      // Answer the initial browser offer, then offer the host downlinks as the SFU would.
      const {sdp} = await expectEvent('sdp_offer');
      assert.match(sdp,/a=content:slides/);
      assert(sdp.includes('a=msid:self-screen '));
      const answer = await page.evaluate(async sdp=>{
        window.rtc = new RTCPeerConnection();
        await rtc.setRemoteDescription({type:'offer',sdp});
        await rtc.setLocalDescription(await rtc.createAnswer());
        if (rtc.iceGatheringState!=='complete') await new Promise(res=>{
          rtc.onicegatheringstatechange=()=>{ if(rtc.iceGatheringState==='complete')res() };
        });
        return rtc.localDescription.sdp;
      },sdp);
      event({type:'sdp_answer',sdp:answer});
      const c=await expectEvent('ice_candidate');
      await page.evaluate(c=>rtc.addIceCandidate({candidate:c.candidate,sdpMid:c.sdp_mid,sdpMLineIndex:c.sdp_mline_index}),c);
      await page.waitForFunction(()=>rtc.connectionState==='connected');
      await check('connecting',false);
      const offer = await page.evaluate(async ()=>{
        const stream=await navigator.mediaDevices.getUserMedia({audio:true,video:true});
        for(const t of stream.getTracks())rtc.addTransceiver(t,{direction:'sendonly',streams:[stream]});
        await rtc.setLocalDescription(await rtc.createOffer());
        return rtc.localDescription.sdp.replaceAll(stream.id,'host');
      });
      event({type:'sdp_offer',sdp:offer});
      event({type:'peer_media_updated',peer_id:'host',video_muted:false,audio_muted:false});
      const reply = await expectEvent('sdp_answer');
      await page.evaluate(sdp=>rtc.setRemoteDescription({type:'answer',sdp}),reply.sdp);
      await page.waitForFunction(()=>document.querySelectorAll('#tiles video')[1].videoWidth>0);
      await size('remote');
      assert(await page.evaluate(()=>cameraPrefs.some(p=>p.encodings.some(e=>e.maxBitrate===2000000&&e.maxFramerate===30))));
      assert.deepEqual(await page.evaluate(()=>hints),[['video','jitterBufferTarget',0],['video','playoutDelayHint',0]]);
      await page.waitForFunction(()=>document.querySelector('#netPill').textContent.includes('ms'));
      await page.evaluate(()=>{
        window.rejectedPreferences=[];
        RTCRtpSender.prototype.setParameters=async function(p){
          rejectedPreferences.push(p);
          throw new DOMException('Unsupported preference','NotSupportedError');
        };
      });
      await click('share');
      await expectEvent('update_media_state',m=>m.screen_sharing);
      await page.waitForSelector('.screen.focus video');
      await page.locator('.screen video').dispatchEvent('wheel',{deltaY:-150});
      assert.match(await page.locator('.screen video').getAttribute('style'),/scale\(1\./);
      await size('share');
      await page.waitForFunction(()=>rejectedPreferences.some(p=>p.degradationPreference==='balanced'&&
        p.encodings.some(e=>e.maxBitrate===12000000&&e.maxFramerate===60)));
      assert.match(await page.textContent('#shareTier'),/^Source |^Default/);
      assert.notEqual(await page.evaluate(()=>document.querySelector('.screen video').srcObject.getVideoTracks()[0].contentHint),'detail');
      assert(await page.evaluate(()=>{
        const tile=document.querySelector('#hero .screen'),hero=tile.parentElement;
        return tile.offsetWidth===hero.clientWidth && tile.offsetHeight===hero.clientHeight &&
          getComputedStyle(tile.querySelector('video')).objectFit==='contain';
      }));
      await page.locator('.screen video').dispatchEvent('wheel',{deltaY:-3000});
      assert.match(await page.locator('.screen video').getAttribute('style'),/scale\(5\)/);
      await click('view');
      await gallery(3,2);
      const thumbnail = page.locator('#grid .tile.screen');
      assert(await thumbnail.isVisible());
      assert.equal(await thumbnail.locator('video').evaluate(v=>getComputedStyle(v).transform),'none');
      await thumbnail.click();
      await page.waitForSelector('#hero .screen.focus video');
      await check('sharing');
      await page.evaluate(()=>document.querySelector('.screen video').srcObject.getVideoTracks()[0].dispatchEvent(new Event('ended')));
      await check('sharing',false);
      event({type:'host_control_applied',command:{action:'mute_peer',peer_id:'self'}});
      await expectEvent('update_media_state',m=>m.audio_muted);
      await click('mic');
      await check('flip',false);
    } else {
      await click('share');
      await check('sharing');
      await page.waitForFunction(()=>document.querySelector('.screen video')?.videoWidth===640);
      await click('stopShare');
      await check('sharing',false);
    }
    await page.waitForFunction(()=>!document.querySelector('.screen'));
    if (await page.isVisible('.spot')) await click('view');
    assert.equal(events.filter(m=>m.type==='update_media_state').at(-1).screen_sharing,false);
    await click('view');
    await page.waitForSelector('.spot .focus');
    const filmstrip=await page.locator('.spot #grid .tile').evaluateAll(tiles=>tiles.map(t=>t.getBoundingClientRect()));
    assert(filmstrip.length>0 && filmstrip.every(r=>Math.abs(r.width/r.height-16/9)<.02));
    await click('view');
    await page.waitForSelector('.spot',{state:'detached'});
    event({type:'recording_state_changed',recording_active:true,by_peer_id:'host',by_name:'Anna'});
    await check('rec');
    await page.waitForFunction(()=>document.querySelector('#toast').textContent.includes('Anna'));
    event({type:'recording_state_changed',recording_active:false,by_peer_id:'host'});
    await check('rec',false);
    const record=async()=>{
      await click('record');
      await expectEvent('set_recording_state',m=>m.recording);
      await check('rec');
      await page.waitForTimeout(1100);
    };
    const save=async stop=>{
      const download=page.waitForEvent('download');
      await click(stop);
      const file=await download;
      assert.match(file.suggestedFilename(),/^Hagency-Meet-839204518-\d+\.(webm|mp4)$/);
      const bytes=readFileSync(await file.path());
      assert(bytes.length>1000);
      // Decode the saved container rather than trusting MediaRecorder.start().
      const tracks=await page.evaluate(async base64=>{
        const v=document.createElement('video');
        v.muted=true;
        v.src=URL.createObjectURL(new Blob([Uint8Array.from(atob(base64),s=>s.charCodeAt(0))]));
        await v.play();
        const tracks=v.captureStream().getTracks().map(t=>t.kind);
        URL.revokeObjectURL(v.src);
        v.pause();
        return [v.videoWidth,v.videoHeight,tracks.sort()];
      },bytes.toString('base64'));
      assert.deepEqual(tracks,[1280,720,['audio','video']]);
      await expectEvent('set_recording_state',m=>!m.recording);
    };
    await record();
    await save('record');
    await check('rec',false);
    // Simulate the other presenter and user activation expiring while they decide.
    const presenter=screen_sharing=>event({type:'peer_media_updated',peer_id:'host',screen_sharing});
    presenter(true);
    await page.waitForSelector('.focus.screen');
    await click('view');
    await page.locator('#grid .tile.screen').click();
    await page.waitForSelector('#hero .screen.focus');
    await click('share');
    await expectEvent('request_screen_share');
    event({type:'screen_share_request_result',approved:false,request_id:'x'});
    await page.waitForFunction(()=>/declined|拒绝/.test(document.querySelector('#toast').textContent));
    if (!mobile) await page.evaluate(()=>{
      const md=navigator.mediaDevices;
      const real=md.getDisplayMedia.bind(md);
      md.getDisplayMedia=async options=>{
        md.getDisplayMedia=real;
        throw new DOMException('expired','InvalidStateError');
      };
    });
    await click('share');
    await page.waitForFunction(()=>/approval|等待/.test(document.querySelector('#toast').textContent));
    event({type:'screen_share_request_result',approved:true,request_id:'y'});
    if(!mobile) await click('approve');
    await check('sharing');
    await page.waitForSelector('.focus.screen video');
    assert.match(await page.textContent('.focus.screen small'),/Guest/);
    presenter(false);
    for(const approved of [false,true]){
      const request_id=String(approved);
      event({type:'screen_share_requested',request_id,requester_name:'Rae',requester_peer_id:'host'});
      await check('takeover');
      assert.match(await page.textContent('#question'),/Rae/);
      await click(approved?'approve':'decline');
      await expectEvent('respond_screen_share_request',m=>m.request_id===request_id && m.approved===approved);
      await check('sharing',!approved);
    }
    await click('share');
    await check('sharing');
    event({type:'peer_media_updated',peer_id:'self',screen_sharing:false});
    await check('sharing',false);
    await click('hand');
    await expectEvent('raise_hand',m=>m.raised);
    event({type:'peer_joined',participant:{peer_id:'other',display_name:'Chris',unmute_blocked:true}});
    event({type:'peer_media_updated',peer_id:'host',speaking_level:.9,audio_muted:false,video_muted:true,screen_sharing:false});
    await page.waitForSelector('#tiles .active');
    await gallery(3,2);
    for(let i=4;i<=9;i++){
      event({type:'peer_joined',participant:{peer_id:'p'+i,display_name:'Guest '+i,audio_muted:true}});
      await gallery(i,i<=4?2:3);
    }
    await size('nine');
    for(let i=4;i<=9;i++)event({type:'peer_left',peer_id:'p'+i});
    await click('chat');
    assert.match(await page.locator('#messages').evaluate(n=>getComputedStyle(n,':before').content),/No messages yet|暂无聊天消息/);
    await click('people');
    await page.waitForSelector('#roster p:nth-child(3)');
    event({type:'peer_agents_updated',peer_id:'host',personal_agent_count:2,personal_agents:['A','B']});
    for (const parent of ['.tile','#roster']) {
      const badge=page.locator(parent+' b[title="A, B"]');
      await badge.waitFor();
      assert.equal(await badge.textContent(),'✦ 2 Agent');
    }
    assert(!await page.isVisible('#agents'));
    assert(!await page.isVisible('#whisper'));
    event({type:'peer_agents_updated',peer_id:'host',personal_agent_count:0,personal_agents:[]});
    await size('people');
    await check('roster p:last-child strong');
    event({type:'peer_media_updated',peer_id:'other',unmute_blocked:false,audio_muted:false});
    await check('roster p:last-child strong',false);
    await page.waitForSelector('#roster p.speaking');
    assert.equal(await style('#roster p.speaking .avatar','outlineColor'),'rgb(16, 185, 129)');
    assert.equal(await style('#roster .avatar','width'),'30px');
    await fill('search','aNNa');
    assert.equal(await page.locator('#roster p').count(),1);
    await fill('search',mobile?'访客':'guest');
    assert.equal(await page.locator('#roster p').count(),2);
    await fill('search','');
    const arrival=(id,name)=>event({type:'waiting_guest_arrived',wait_id:id,display_name:name});
    const applied=command=>event({type:'host_control_applied',command});
    const expectCommand=action=>expectEvent('host_control',m=>m.command.action===action);
    arrival('hidden','Hidden');
    await check('hostShare',false);
    assert.equal(await page.locator('#roster button').count(),0);
    // A server block must close the microphone and prevent reacquisition.
    const role=(peer_id,role)=>event({type:'peer_role_updated',peer_id,role});
    const blocked=(peer_id,unmute_blocked)=>event({type:'peer_media_updated',peer_id,unmute_blocked});
    const block=(peer_id,allow_self_unmute)=>({action:'set_peer_unmute_allowed',peer_id,allow_self_unmute});
    const expectToast=text=>page.waitForFunction(t=>document.querySelector('#toast').textContent===t,text);
    const selfBlocked=async()=>{
      await check('roster p:first-child strong');
      await check('mic.off');
      const count=events.filter(m=>m.type==='update_media_state'&&!m.audio_muted).length;
      await click('mic');
      await expectToast(mobile?'主持人已禁止您自行开麦':'The host disabled self-unmute.');
      assert.equal(events.filter(m=>m.type==='update_media_state'&&!m.audio_muted).length,count);
    };
    blocked('self',true);
    await selfBlocked();
    applied({action:'request_unmute',peer_id:'self'});
    await check('roster p:first-child strong',false);
    await check('mic.off'); // Permission never starts the microphone.
    if (!mobile) {
      await click('mic');
      await check('mic.off',false);
    }
    applied(block('self',false));
    await selfBlocked();
    applied(block('self',true));
    await check('roster p:first-child strong',false);
    await check('mic.off');
    // A late permission result must not restore capture after a room-wide block.
    if (!mobile) {
      await page.evaluate(()=>{
        const md=navigator.mediaDevices;
        const capture=md.getUserMedia.bind(md);
        md.getUserMedia=async c=>{
          md.getUserMedia=capture;
          const stream=await capture(c);
          window.delayed=stream.getAudioTracks()[0];
          return new Promise(resolve=>window.releaseMic=()=>resolve(stream));
        };
      });
      await click('mic');
      await page.waitForFunction(()=>window.releaseMic);
    }
    applied({action:'mute_all',allow_self_unmute:false});
    await selfBlocked();
    if (!mobile) {
      await page.evaluate(()=>window.releaseMic());
      await page.waitForFunction(()=>window.delayed.readyState==='ended');
      await check('mic.off');
    }
    applied({action:'mute_all',allow_self_unmute:true});
    await check('roster strong',false);
    await check('mic.off');

    // The host password is separate from the entry PIN and can start with zero.
    await click('claimHostBtn');
    await fill('hostPin','1');
    await page.locator('#claimHostBox [type=reset]').click();
    await check('claimHostBox',false);
    await click('claimHostBtn');
    assert.equal(await page.inputValue('#hostPin'),'');
    await size('claim');
    const claimPin=async host_passcode=>{
      await fill('hostPin',host_passcode);
      await click('claimHostSubmit');
      assert.deepEqual(await expectEvent('claim_host',m=>m.host_passcode===host_passcode),
        {type:'claim_host',host_passcode});
    };
    await fill('hostPin','12345x');
    await click('claimHostSubmit');
    await expectToast(mobile?'请输入6位数字':'Enter 6 digits');
    assert(!events.some(m=>m.type==='claim_host'));
    await claimPin('123456');
    event({type:'host_claim_result',approved:false,reason:'wrong_password'});
    await expectToast(mobile?'主持人密码错误':'Incorrect host PIN');
    await check('hostShare',false);
    await claimPin('333333');
    event({type:'host_claim_result',approved:false,reason:'too_many_attempts'});
    await expectToast(mobile?'尝试次数过多，请稍后再试':'Too many attempts. Try later');
    blocked('self',true);
    await check('roster p:first-child strong');
    await claimPin('001024');
    event({type:'host_claim_result',approved:true,...(mobile?{host_passcode:'059432'}:{})});
    await expectToast(mobile?'您已成为主持人':'You are the host');
    await check('claimHostBox',false);
    await check('claimHostBtn',false);
    await check('hostShare');
    await check('roster p:first-child strong',false);
    await check('mic.off');
    const secret=mobile?'059432':'001024';
    assert((await page.textContent('#secret')).includes(secret));
    if (mobile) await page.evaluate(()=>Object.defineProperty(navigator,'clipboard',{value:{writeText:async text=>window.copied=text}}));
    await click('secret');
    assert.equal(await page.evaluate(()=>window.copied),secret);
    await click('copy');
    await expectToast(mobile?'邀请信息已复制':'Invite copied');
    assert(!(await page.evaluate(()=>window.copied)).includes(secret));
    await size('host');
    const actions=page.locator('#roster p:last-child .actions button');
    assert.equal(await actions.count(),4);
    await actions.nth(2).click();
    assert.equal((await expectCommand('set_co_host')).command.is_cohost,true);
    applied({action:'set_co_host',peer_id:'other',is_cohost:true});
    await page.waitForFunction(()=>/Revoke co-host|取消联席/.test(document.querySelector('#roster').textContent));
    await actions.nth(2).click();
    await expectEvent('host_control',m=>m.command.action==='set_co_host'&&!m.command.is_cohost);
    role('self','co_host');
    await check('secret',false);
    assert.equal(await page.textContent('#secret'),'');
    await check('hostShare');
    await check('roster .actions',false); // A co-host cannot control another moderator.
    role('other','member');
    await check('roster .actions');
    assert.equal(await actions.count(),3);
    role('self','guest');
    await check('hostShare',false);
    await check('claimHostBtn');
    role('self','host');
    await check('hostShare');
    await check('secret',false);
    assert.equal(await actions.count(),4);
    await click('leave');
    await check('exit');
    role('self','guest');
    await check('exit',false);
    await click('people');
    await check('hostShare',false);
    await check('claimHostBtn');
    event({type:'host_control_applied',command:{action:'set_co_host',peer_id:'self',is_cohost:true}});
    await check('hostShare');
    arrival('a','Zoë');
    arrival('b','陈洁');
    arrival('a','Zoë');
    await check('people.dot');
    await check('waiting p:nth-of-type(2)');
    assert.equal(await page.locator('#waiting p').count(),2);
    assert.equal(await style('#waiting .avatar','backgroundColor'),'rgb(53, 108, 176)');
    await size('waiting');
    await page.locator('#waiting p button').first().click();
    assert.equal((await expectCommand('admit_waiting')).command.wait_id,'a');
    applied({action:'admit_waiting',wait_id:'a'});
    await check('waiting p:nth-of-type(2)',false);
    await page.locator('#waiting p button').last().click();
    assert.equal((await expectCommand('reject_waiting')).command.wait_id,'b');
    applied({action:'reject_waiting',wait_id:'b'});
    await check('people.dot',false);
    arrival('c','Test');
    await page.locator('#waiting div button').click();
    await expectCommand('admit_all_waiting');
    applied({action:'admit_all_waiting'});
    await check('waiting p',false);
    await check('people.dot',false);
    await page.locator('#bar button').first().click();
    assert.equal((await expectCommand('mute_all')).command.allow_self_unmute,true);
    await page.locator('#bar button').nth(1).click();
    assert.equal((await expectCommand('set_locked')).command.locked,true);
    applied({action:'set_locked',locked:true});
    await page.waitForFunction(()=>/Locked|已锁定/.test(document.querySelector('#bar').textContent));
    await click('hostShare');
    await expectEvent('host_control',m=>m.command.action==='set_guest_screen_share' && !m.command.allowed);
    applied({action:'set_guest_screen_share',allowed:false});
    await page.waitForFunction(()=>/Allow guest sharing|允许访客共享/.test(document.querySelector('#hostShare').textContent));
    await click('hostShare');
    await expectEvent('host_control',m=>m.command.action==='set_guest_screen_share' && m.command.allowed);
    applied({action:'set_guest_screen_share',allowed:true});
    await page.waitForFunction(()=>/Disable guest sharing|禁止访客共享/.test(document.querySelector('#hostShare').textContent));
    const hardMute={action:'mute_all',allow_self_unmute:false};
    await page.locator('#bar button').filter({hasText:/Block all mics|全员禁麦/}).click();
    await expectEvent('host_control',m=>m.command.action==='mute_all'&&!m.command.allow_self_unmute);
    applied(hardMute);
    await check('roster p:last-child strong');
    assert.equal(await page.locator('#roster strong').count(),1);
    for (const allow of [true,false]) {
      await actions.nth(1).click();
      const message=await expectEvent('host_control',m=>m.command.action==='set_peer_unmute_allowed'&&
        m.command.allow_self_unmute===allow);
      assert.deepEqual(message.command,block('other',allow));
      applied(message.command);
      await check('roster p:last-child strong',!allow);
      await check('roster p:last-child .mic.off');
    }
    applied({action:'request_unmute',peer_id:'other'});
    await check('roster p:last-child strong',false);
    event({type:'peer_media_updated',peer_id:'other',audio_muted:false});
    await check('roster p:last-child .mic.off',false);
    await page.locator('#roster button').first().focus();
    event({type:'peer_media_updated',peer_id:'other',speaking_level:.8});
    await page.waitForSelector('#roster p.speaking .actions');
    assert(await page.locator('#roster button').first().evaluate(b=>b===document.activeElement));
    await page.locator('#roster button').first().click();
    await expectEvent('host_control',m=>m.command.action==='mute_peer' && m.command.peer_id==='other');
    event({type:'peer_media_updated',peer_id:'other',audio_muted:true,video_muted:true,hand_raised:true,screen_sharing:true});
    await check('roster .share');
    await check('roster .hand');
    await check('roster .mic.off');
    await size('controls');
    await page.locator('#roster button').first().click();
    assert.equal((await expectCommand('request_unmute')).command.peer_id,'other');
    page.once('dialog',d=>d.accept());
    await page.locator('#roster button').last().click();
    assert.equal((await expectCommand('kick_peer')).command.peer_id,'other');
    event({type:'peer_left',peer_id:'other'});
    event({type:'chat_broadcast',sender_peer_id:'host',sender_name:'Host',text:'<img src=x onerror=alert(1)>'});
    await check('chat.dot');
    await click('chat');
    await check('messages');
    assert.equal(await page.locator('#messages img').count(),0);
    await fill('message','Test');
    await page.press('#message','Enter');
    await expectEvent('chat_message',m=>m.text==='Test');
    event({type:'chat_broadcast',sender_peer_id:'self',sender_name:'Guest',text:'Test',sent_at_ms:Date.now()});
    await check('messages .mine');
    assert.match(await page.locator('#messages .mine time').textContent(),/^\d{2}:\d{2}$/);
    assert.equal(await style('#messages .mine','backgroundColor'),'rgb(9, 97, 111)');
    assert.equal(await style('#messages p','backgroundColor'),'rgb(37, 51, 72)');
    await size('chat');
    if (mobile) {
      await page.setViewportSize({width:320,height:568});
      await size('narrow');
      await page.setViewportSize({width:660,height:320});
      await size('landscape');
    }
    await click('close');
    await click('leave');
    await check('exit');
    assert(!events.some(m=>m.command?.action==='end_meeting_for_all'));
    await click('only');
    assert(!events.some(m=>m.command?.action==='end_meeting_for_all'));
    await check('notice');
    assert.equal(await page.locator('audio').count(),0);
    await click('back');
    await check('lobby');
    await page.goto(origin+'/j/839204518?pwd=unused&simcam=1&simscreen=1&sim=1');
    assert.equal(page.url(),origin+'/j/839204518?simcam=1&simscreen=1&sim=1');
    await check('lobby');
    await page.waitForFunction(()=>document.querySelector('#preview video').videoWidth===320);
    await size('demo');
    assert(await page.isChecked('#sim'));
    await check('switch',false);
    assert(await page.evaluate(()=>{
      const video=document.querySelector('#preview video');
      const track=video.srcObject.getVideoTracks()[0];
      document.querySelector('#switch').click();
      return track.readyState==='live' && video.srcObject?.getVideoTracks()[0]===track;
    }));
    await click('videoOff');
    await check('preview video',false);
    await click('videoOff');
    await page.waitForFunction(()=>document.querySelector('#preview video').videoHeight===180);
    await click('sim');
    await check('preview video',false);
    assert.equal(await page.inputValue('#name'),'Guest');
    if (!mobile) {
      for (const solo of [false,true]) {
        participants=[{...person,role:'host'}];
        if(!solo) participants.push({peer_id:'other',display_name:'Ana',role:'member'});
        events.length=0;
        await click('sim');
        await fill('pin','023456');
        await click('enter');
        await expectEvent('update_media_state');
        await click('share');
        await page.waitForFunction(()=>document.querySelector('.screen video')?.videoWidth===640);
        if (!solo) await record();
        await click('leave');
        if (!solo) {
          await check('exit');
          await size('exit');
          assert(!events.some(m=>m.command?.action==='end_meeting_for_all'));
          await click('end');
          await expectCommand('end_meeting_for_all');
          const saved=page.waitForEvent('download');
          event({type:'meeting_ended'});
          await saved;
          await expectEvent('set_recording_state',m=>!m.recording);
        } else await expectCommand('end_meeting_for_all');
        await check('notice');
        await click('back');
      }
      // Emulate engines that omit the stream ID on an empty video sender.
      await page.addInitScript(()=>{
        RTCRtpTransceiver.prototype.setCodecPreferences=()=>{throw new Error('Unsupported')};
        const proto=RTCPeerConnection.prototype;
        const get=Object.getOwnPropertyDescriptor(proto,'localDescription').get;
        Object.defineProperty(proto,'localDescription',{get(){
          const d=get.call(this);
          if(!d)return d;
          const parts=d.sdp.split('\nm=');
          parts[3]=parts[3].replace(/^a=msid:.*\r\n/m,'');
          return {type:d.type,sdp:parts.join('\nm=')};
        }});
        const md=navigator.mediaDevices;
        const real=md.getDisplayMedia.bind(md);
        md.getDisplayMedia=async options=>{
          window.displayOptions=options;
          const stream=await real(options);
          window.displayTrack=stream.getVideoTracks()[0];
          return stream;
        };
        // The screen sender has no encodings until the next offer is installed.
        const readParams=RTCRtpSender.prototype.getParameters;
        RTCRtpSender.prototype.getParameters=function(){
          const params=readParams.call(this);
          if (window.displayTrack && this.track===displayTrack && !window.screenReady) {
            window.emptySeen=true;
            params.encodings=[];
          }
          return params;
        };
        const setLocal=proto.setLocalDescription;
        proto.setLocalDescription=async function(description){
          await setLocal.call(this,description);
          if (window.emptySeen && description.type==='offer') window.screenReady=true;
        };
        const schedule=window.setInterval;
        window.setInterval=(fn,ms,...args)=>schedule(fn,ms===1000?60000:ms,...args);
      });
      meeting.has_passcode=false;
      participants=[{...person,role:'guest',unmute_blocked:true}];
      events.length=0;
      await page.goto(origin+'/j/839204518?simcam=1');
      await check('lobby');
      await check('pin',false);
      await click('enter');
      assert.deepEqual(requests.at(-1),{display_name:'Guest'});
      assert.equal((await expectEvent('update_media_state')).audio_muted,true);
      await click('people');
      await selfBlocked();
      await click('close');
      const first=await expectEvent('sdp_offer');
      assert(!first.sdp.includes('a=msid:self-screen'));
      for (const video of first.sdp.split('\nm=').filter(p=>p.startsWith('video '))) {
        const pt=video.split(' ')[3];
        if (/ H264\//i.test(video)) assert(video.includes('a=rtpmap:'+pt+' H264/'));
      }
      const answer=await page.evaluate(async sdp=>{
        window.rtc=new RTCPeerConnection();
        await rtc.setRemoteDescription({type:'offer',sdp});
        await rtc.setLocalDescription(await rtc.createAnswer());
        return rtc.localDescription.sdp;
      },first.sdp);
      event({type:'sdp_answer',sdp:answer});
      await click('share');
      await check('sharing');
      assert.deepEqual(await page.evaluate(()=>window.displayOptions),{video:{cursor:'always',frameRate:{ideal:60,max:60},width:{ideal:2560,max:2560},height:{ideal:1440,max:1600}},audio:false});
      const next=await expectEvent('sdp_offer',m=>m.sdp.includes('a=msid:self-screen '));
      assert(next.sdp.split('\nm=')[3].includes('a=content:slides'));
      await page.waitForFunction(()=>window.emptySeen && window.screenReady &&
        document.querySelector('#shareTier').textContent==='1440p60');
      await click('stopShare');
      await click('leave');
      meeting.has_passcode=true;
    }
    assert.deepEqual(errors,[]);
    await page.close();
    console.log(mobile?'LAN passed':'Desktop passed');
  }
})().catch(e=>{console.error(e);process.exitCode=1}).finally(()=>browser?.close());
