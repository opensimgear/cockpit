// Run one disposable Linux gateway and forward only its loopback WSS endpoint.
// The iOS simulator can reach the host directly. Android uses a dedicated adb reverse.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {once} from 'node:events';
import {createServer} from 'node:net';
import {join} from 'node:path';
import {createInterface} from 'node:readline';

export async function withHost(args,run,adb){
  assert.match(args.container,/^[a-zA-Z0-9][a-zA-Z0-9_.-]*$/);
  let port;
  const script=join(args['vm-source'],'tests/companion-mobile/loopback.py');
  const execute=(...command)=>spawn('docker',['exec','-i',args.container,...command],
    {stdio:['pipe','pipe','inherit']});
  const clients=new Set();
  const bridges=new Set();
  function interruptTransport(){
    for(const client of clients)client.destroy();
  }
  const listener=createServer(client=>{
    const bridge=execute('python3','-B',script,'--port',port,'--relay');
    bridges.add(bridge);
    clients.add(client);
    bridge.stdin.on('error',()=>client.destroy());
    bridge.stdout.pipe(client).pipe(bridge.stdin);
    client.on('close',()=>{bridge.stdin.end();clients.delete(client);});
    client.on('error',()=>bridge.stdin.end());
    bridge.on('exit',()=>{bridges.delete(bridge);client.destroy();});
  });
  listener.listen(0,'127.0.0.1');
  await once(listener,'listening');
  port=String(listener.address().port);
  const host=execute('dbus-run-session','--','python3','-B',script,'--port',port,
    '--service',args.service,'--scratch',args['vm-scratch']);
  const ended=once(host,'exit');
  const replies=createInterface({input:host.stdout})[Symbol.asyncIterator]();
  async function send(command){
    if(command)host.stdin.write(command+'\n');
    const timer=setTimeout(()=>host.kill(),20000);
    try{
      const line=await replies.next();
      if(line.done)throw Error('Loopback service exited');
      return JSON.parse(line.value);
    }finally{clearTimeout(timer);}
  }
  let reversed=false;
  try{
    assert.equal((await send()).ready,true);
    if(adb){
      adb('reverse','--no-rebind','tcp:'+port,'tcp:'+port);
      reversed=true;
    }
    await run(send,interruptTransport);
  }finally{
    listener.close();
    interruptTransport();
    try{
      if(reversed)adb('reverse','--remove','tcp:'+port);
      // An idle client's presence connection may still be starting in Docker.
      // Drain pending relays while their destination is still available.
      const signal=AbortSignal.timeout(5000);
      await Promise.all([...bridges].map(bridge=>once(bridge,'exit',{signal})));
    }finally{
      host.stdin.end('exit\n');
      const [exit]=await ended;
      assert.equal(exit,0,'Loopback host shutdown failed');
    }
  }
}
