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
const meeting = {title:'Engineering weekly',host_display_name:'Anna Lee',participant_count:2,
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
    let sock;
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
        if (data.pwd_token==='bad') return route.fulfill({status:403,json:{code:'invalid_passcode'}});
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
          event({type:'welcome',self_peer_id:'self',meeting,ice_servers:[],participants:[person,host]});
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
    await page.goto(origin+(mobile?'/room/#?roomId=839204518&pwd=bad':'/j/839-204-518?pwd=good%26more'));
    await check('badge');
    await check('pin',false);
    assert.equal(await page.getAttribute('#deep','href'),'hagency://meet/839204518?pwd='+(mobile?'bad':'good%26more'));
    await fill('name','Guest');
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
    if (mobile) {
      await check('pin');
      await fill('pin','023456');
      await click('enter');
      await check('notice');
      await expectEvent('auth',m=>m.session_ticket==='wait');
      assert.deepEqual(requests[1],{display_name:'Guest',passcode:'023456'});
      event({type:'waiting_room_decision',admitted:true,session_ticket:'session'});
    } else assert.deepEqual(requests[0],{display_name:'Guest',pwd_token:'good&more'});
    await check('stage');
    await expectEvent('auth',m=>m.session_ticket==='session');
    const state=await expectEvent('update_media_state');
    assert.equal(state.video_muted,mobile);
    assert.equal(state.audio_muted,mobile);
    await size('stage');
    const gallery = async (count,columns)=>{
      await page.waitForFunction(n=>document.querySelectorAll('#grid .tile').length===n,count);
      const boxes=await page.locator('#grid .tile').evaluateAll(tiles=>tiles.map(t=>t.getBoundingClientRect()));
      assert.equal(boxes.filter(b=>b.top===boxes[0].top).length,columns);
      for (const b of boxes) assert(Math.abs(b.width/b.height-16/9)<0.01);
    };
    await gallery(2,mobile?1:2);
    assert.equal(await page.isVisible('#shield'),!mobile);
    assert.match(await page.textContent('#clock'),/^\d+:\d{2}$/);
    if (!mobile) {
      await page.evaluate(()=>Object.defineProperty(navigator,'clipboard',{value:{writeText:async text=>window.copied=text}}));
      await click('invite');
      assert.match(await page.evaluate(()=>window.copied),/839-204-518/);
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
    await click('people');
    await page.waitForSelector('#roster p:nth-child(3)');
    await size('people');
    await check('hostShare',false);
    assert.equal(await page.locator('#roster button').count(),0);
    event({type:'host_control_applied',command:{action:'set_co_host',peer_id:'self',is_cohost:true}});
    await check('hostShare');
    await click('hostShare');
    await expectEvent('host_control',m=>m.command.action==='set_guest_screen_share' && !m.command.allowed);
    await page.locator('#roster button').first().click();
    await expectEvent('host_control',m=>m.command.action==='mute_peer' && m.command.peer_id==='other');
    event({type:'peer_left',peer_id:'other'});
    event({type:'chat_broadcast',sender_peer_id:'host',sender_name:'Host',text:'<img src=x onerror=alert(1)>'});
    await check('chat.dot');
    await click('chat');
    await check('messages');
    assert.equal(await page.locator('#messages img').count(),0);
    await fill('message','Test');
    await page.press('#message','Enter');
    await expectEvent('chat_message',m=>m.text==='Test');
    await size('chat');
    if (mobile) {
      await page.setViewportSize({width:320,height:568});
      await size('narrow');
      await page.setViewportSize({width:660,height:320});
      await size('landscape');
    }
    await click('close');
    if (mobile) event({type:'meeting_ended'});
    else await click('leave');
    await check('notice');
    assert.equal(await page.locator('audio').count(),0);
    await click('back');
    await check('lobby');
    await page.goto(origin+'/j/839204518?simcam=1');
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
    assert.deepEqual(errors,[]);
    await page.close();
    console.log(mobile?'LAN passed':'Desktop passed');
  }
})().catch(e=>{console.error(e);process.exitCode=1}).finally(()=>browser?.close());
