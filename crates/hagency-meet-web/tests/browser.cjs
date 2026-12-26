// Optional regression check: node tests/browser.cjs with Playwright and Chromium installed.
// Requests stay inside route handlers. The desktop case uses a second RTCPeerConnection
// for real SDP, ICE and media. The mobile case runs in an insecure context with no capture.
const { chromium } = require('playwright');
const { strict: assert } = require('node:assert');
const { readFileSync } = require('node:fs');
const { join } = require('node:path');
const path = name=>join(__dirname,'../assets/',name);
const html = readFileSync(path('index.html'),'utf8');
const hash = require('node:crypto').createHash('sha256').update(readFileSync(join(__dirname,'../src/app.js'))).digest('hex');
assert(readFileSync(path('app.js'),'utf8').split('\n')[0].includes(hash),'Rebuild assets/app.js with sh bundle.sh');
const meeting = {live_started_at_ms:5000,server_now_ms:3666000,title:'Engineering weekly',host_display_name:'Anna Lee',participant_count:2,
  has_passcode:true,guest_screen_share_allowed:true,status:'live',locked:false};
const person = {peer_id:'self',display_name:'Guest',audio_muted:false,video_muted:false};
const host = {peer_id:'host',display_name:'Anna Lee',role:'host',audio_muted:false,video_muted:true};
let browser;
(async()=>{
  browser = await chromium.launch({executablePath:process.env.CHROME_PATH,args:[
    '--use-fake-device-for-media-stream','--use-fake-ui-for-media-stream','--auto-select-desktop-capture-source=Entire screen']});
  for (const mobile of [false,true]) {
    const viewport = mobile?{width:360,height:780}:{width:1300,height:800};
    const page = await browser.newPage({viewport,isMobile:mobile,hasTouch:mobile,locale:mobile?'zh-CN':'en-US'});
    page.setDefaultTimeout(10000);
    const errors=[], events=[], requests=[];
    let sock,participants=[person,host];
    const event = msg=>sock.send(JSON.stringify(msg));
    page.on('pageerror',e=>{console.error(e);errors.push(e)});
    const origin = mobile?'http://192.0.2.1:8090':'https://meet.invalid';
    const ws_url=origin.replace('http','ws')+'/api/v1/ws';
    await page.route('**/*',route=>{
      const req=route.request();
      const url=new URL(req.url());
      if (url.pathname.startsWith('/assets/')) return route.fulfill({path:path(url.pathname.split('/').pop())});
      if (url.pathname.endsWith('/preview')) return route.fulfill({json:meeting});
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
    meeting.locked=true;
    await page.goto(origin+'/?code=839-204-518');
    await check('error');
    assert(await page.isDisabled('#enter'));
    meeting.locked=false;
    await click('refresh');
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
    const lang=()=>page.locator('html').getAttribute('lang');
    assert.equal(await lang(),mobile?'zh-CN':'en');
    await click('lang');
    assert.equal(await lang(),mobile?'en':'zh-CN');
    await click('lang');
    await click('enter');
    await check('error');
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
    assert.deepEqual(await page.locator('nav button').evaluateAll(buttons=>buttons.map(b=>b.id)),
      ['mic','cam','share','record','hand','copy','people','chat','leave']);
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
      await click('share');
      await expectEvent('update_media_state',m=>m.screen_sharing);
      await page.waitForSelector('.screen.focus video');
      await page.locator('.screen video').dispatchEvent('wheel',{deltaY:-150});
      assert.match(await page.locator('.screen video').getAttribute('style'),/scale\(1\./);
      await size('share');
      await page.locator('.screen video').dispatchEvent('wheel',{deltaY:-3000});
      assert.match(await page.locator('.screen video').getAttribute('style'),/scale\(5\)/);
      await click('view');
      await gallery(3,2);
      await click('view');
      await page.waitForSelector('.screen.focus video');
      await check('sharing');
      await page.evaluate(()=>document.querySelector('.screen video').srcObject.getVideoTracks()[0].dispatchEvent(new Event('ended')));
      await check('sharing',false);
      event({type:'host_control_applied',command:{action:'mute_peer',peer_id:'self'}});
      await expectEvent('update_media_state',m=>m.audio_muted);
      await click('mic');
      await click('flip');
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
    event({type:'peer_joined',participant:{peer_id:'other',display_name:'Chris'}});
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
    await size('people');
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
    await page.goto(origin+'/j/839204518?pwd=unused&simcam=1&simscreen=1');
    assert.equal(page.url(),origin+'/j/839204518?simcam=1&simscreen=1');
    await check('lobby');
    await page.waitForFunction(()=>document.querySelector('#preview video').videoWidth===320);
    await size('demo');
    assert(await page.isChecked('#sim'));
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
        md.getDisplayMedia=options=>{
          window.displayOptions=options;
          return real(options);
        };
      });
      meeting.has_passcode=false;
      events.length=0;
      await page.goto(origin+'/j/839204518?simcam=1');
      await check('lobby');
      await check('pin',false);
      await click('enter');
      assert.deepEqual(requests.at(-1),{display_name:'Guest'});
      const first=await expectEvent('sdp_offer');
      assert(!first.sdp.includes('a=msid:self-screen'));
      const answer=await page.evaluate(async sdp=>{
        window.rtc=new RTCPeerConnection();
        await rtc.setRemoteDescription({type:'offer',sdp});
        await rtc.setLocalDescription(await rtc.createAnswer());
        return rtc.localDescription.sdp;
      },first.sdp);
      event({type:'sdp_answer',sdp:answer});
      await click('share');
      await check('sharing');
      assert.deepEqual(await page.evaluate(()=>window.displayOptions),{video:{frameRate:15},audio:false});
      const next=await expectEvent('sdp_offer',m=>m.sdp.includes('a=msid:self-screen '));
      assert(next.sdp.split('\nm=')[3].includes('a=content:slides'));
      await click('stopShare');
      await click('leave');
      meeting.has_passcode=true;
    }
    assert.deepEqual(errors,[]);
    await page.close();
    console.log(mobile?'LAN passed':'Desktop passed');
  }
})().catch(e=>{console.error(e);process.exitCode=1}).finally(()=>browser?.close());
