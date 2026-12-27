// Exercise both paths without a browser or an installed media stack.
const assert = require('node:assert/strict');
const vm = require('node:vm');
const source = require('node:fs').readFileSync(require.resolve('../src/app.js'), 'utf8');
const window = {};
const sandbox = {window};
vm.runInNewContext(source.slice(source.indexOf('function videoOrder('),
  source.indexOf('function receive(')),sandbox);

const codecs = Object.freeze(['','64001f','42001f','42e02a','42e01f'].flatMap((profile,i)=>{
  const payloadType=96+i*2;
  return [
    Object.freeze({payloadType,mimeType:profile?'video/H264':'video/VP8',
      sdpFmtpLine:profile?'profile-level-id='+profile+';packetization-mode='+(i===4?0:1):''}),
    Object.freeze({payloadType:payloadType+1,mimeType:'video/rtx',sdpFmtpLine:'apt='+payloadType})
  ];
}));
const expected=[102,103,100,101,98,99,104,105,96,97];
const caps={getCapabilities:()=>({codecs})};
function preferences() {
  let result;
  sandbox.preferH264({setCodecPreferences(value){result=Array.from(value)}});
  return result;
}
window.RTCRtpSender=caps;
assert.deepEqual(preferences().map(c=>c.payloadType),expected);
window.RTCRtpReceiver=caps;
window.RTCRtpSender={getCapabilities(){throw Error('receiver must take precedence')}};
assert.deepEqual(preferences().map(c=>c.payloadType),expected);
const generic=[{mimeType:'video/VP8'}, {mimeType:'video/rtx'}, {mimeType:'video/H264'}];
window.RTCRtpReceiver={getCapabilities:()=>({codecs:generic})};
assert.deepEqual(preferences(),[generic[2],generic[0],generic[1]]);
sandbox.preferH264({setCodecPreferences(){throw Error('unsupported')}});

const prefix='video 9 UDP/TLS/RTP/SAVPF ';
const attrs=codecs.map(({payloadType:pt,mimeType,sdpFmtpLine})=>
  '\r\na=rtpmap:'+pt+' '+mimeType.slice(6)+'/90000'+
  (sdpFmtpLine?'\r\na=fmtp:'+pt+' '+sdpFmtpLine:'')).join('')+'\r\n';
assert.equal(sandbox.preferVideoSdp(prefix+codecs.map(c=>c.payloadType).join(' ')+attrs),
  prefix+expected.join(' ')+attrs);
const vp8=prefix+'96 97\r\na=rtpmap:96 VP8/90000\r\na=fmtp:97 apt=96\r\n';
assert.equal(sandbox.preferVideoSdp(vp8),vp8);
