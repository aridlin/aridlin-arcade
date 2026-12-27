'use strict';
// Local process for Steam's network protocol. Only UI data crosses the pipes.
const readline = require('node:readline');
const SteamUser = require('steam-user');
const { LoginSession, EAuthTokenPlatformType } = require('steam-session');
const QRCode = require('qrcode');

function friend(user, id) {
  const p = user.users[id] || {};
  const state = p.persona_state ?? -1;
  const game = Number(p.game_played_app_id) || 0;
  return { id, name: p.player_name || '', state, game, playing: p.game_name || '' };
}
function message(m, mine) {
  const t = m.server_timestamp;
  const time = t instanceof Date ? Math.floor(t.getTime()/1000) : Number(t) || Math.floor(Date.now()/1000);
  return { time, ordinal: m.ordinal || 0, mine, text: m.modified_message || m.message_no_bbcode || m.message || '' };
}
function attach(user, emit) {
  const allowed = id => user.myFriends[id] === SteamUser.EFriendRelationship.Friend;
  let timer;
  function roster() {
    clearTimeout(timer);
    timer = setTimeout(() => {
      const people = Object.keys(user.myFriends).filter(allowed).map(id => friend(user,id));
      emit({type:'roster', people});
    }, 140);
  }
  for(const name of ['friendsList','friendRelationship','friendPersonasLoaded','user']) user.on(name,roster);
  for(const name of ['friendMessage','friendMessageEcho']) {
    user.chat.on(name, m => {
      const id = m.steamid_friend.toString();
      if(allowed(id)) emit({type:'incoming',id,item:message(m,name==='friendMessageEcho')});
    });
  }
  return async ({type,id,text}) => {
    if(!/^\d{17}$/.test(id) || !allowed(id)) return emit({type:'failed',id,op:type});
    try {
      if(type==='history') {
        const {messages}=await user.chat.getFriendMessageHistory(id,{maxCount:80,wantBbcode:false});
        emit({type:'history',id,items:messages.map(m=>message(m,m.sender.toString()===user.steamID.toString()))});
      } else if(type==='send') {
        if(typeof text!=='string'||!text.trim()||Buffer.byteLength(text)>2000) throw Error();
        const result=await user.chat.sendFriendMessage(id,text,{containsBbCode:false});
        emit({type:'sent',id,item:message(result,true)});
      }
    } catch { emit({type:'failed',id,op:type}); }
  };
}

async function start() {
  const emit = obj => process.stdout.write(JSON.stringify(obj)+'\n');
  const label = 'Aridlin Arcade';
  const session = new LoginSession(EAuthTokenPlatformType.SteamClient,{machineFriendlyName:label});
  session.loginTimeout=90000;
  const user = new SteamUser({dataDirectory:null,autoRelogin:false,enablePicsCache:false});
  let ready=false;
  const fail = reason => {
    ready=false;
    emit({type:'error',reason});
    setTimeout(()=>process.exit(1),100).unref();
  };
  const handle=attach(user,emit);
  const input=readline.createInterface({input:process.stdin,terminal:false});
  input.on('close',()=>process.exit());
  input.on('line',line=>{if(ready) handle(JSON.parse(line)).catch(()=>fail('Steam chat stopped.'));});
  session.on('timeout',()=>fail('Code expired. Connect again for a new code.'));
  session.on('error',()=>fail('Steam sign-in failed. Try connecting again.'));
  user.on('error',()=>fail('Steam connection failed. Try connecting again.'));
  user.on('disconnected',()=>fail('Steam disconnected. Reconnect to chat.'));
  user.on('loggedOn',()=>{
    ready=true;
    user.setPersona(SteamUser.EPersonaState.Online);
    emit({type:'connected'});
  });
  session.on('authenticated',()=>{
    if(process.argv[2]!=='0' && String(session.steamID.accountid)!==process.argv[2])
      return fail('Sign in with the active Steam library account.');
    emit({type:'connecting'});
    user.logOn({refreshToken:session.refreshToken,machineName:label,logonID:0x41524344});
  });
  const result=await session.startWithQR();
  const {size,data}=QRCode.create(result.qrChallengeUrl,{errorCorrectionLevel:'M'}).modules;
  emit({type:'qr',size,pixels:Array.from(data).join('')});
}
module.exports={friend,message,attach};
if(require.main===module) start().catch(()=>process.exit(1));
