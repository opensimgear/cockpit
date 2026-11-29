#!/usr/bin/env python3
"""Exercise real WSS peers through one applied unified profile. No virtual output."""
import argparse
import base64
import hashlib
import importlib.util
import json
import math
import os
from pathlib import Path
import socket
import ssl
import struct
import tempfile
import threading
import time
import uuid
from urllib.parse import urlsplit

ROOT = Path(os.environ.get("OSG_ACCEPTANCE_ROOT", Path(__file__).resolve().parents[1]))
spec = importlib.util.spec_from_file_location("mapping_acceptance", Path(__file__).with_name("mapping-acceptance.py"))
mapping = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mapping)
FRAME_BYTES = 16 * 1024
TRANSFER_BYTES = 13 * 1024 * 1024
PROTOCOL = "opensimgear-companion-v1"
WIDGET_CAPABILITIES = json.loads((ROOT/'scripts/fixtures/compiled-widget-capabilities.json').read_text())


def open_request(instance, publication):
    request = dict(type='open', instanceId=instance, publicationHash=publication['publicationHash'])
    if json.loads(publication['canonicalDocument'])['schemaVersion'] == 4:
        request['widgetCapabilities'] = WIDGET_CAPABILITIES
    return request


def encoded_frame(value, opcode=1):
    payload = value if isinstance(value, bytes) else json.dumps(value, separators=(",", ":")).encode()
    assert len(payload) <= FRAME_BYTES, "Acceptance peer exceeded frame budget"
    mask = os.urandom(4)
    size = len(payload)
    prefix = bytes([0x80 | opcode, 0x80 | size]) if size < 126 else bytes([0x80 | opcode, 0x80 | 126]) + struct.pack("!H", size)
    return prefix + mask + bytes(value ^ mask[index % 4] for index, value in enumerate(payload))


class Socket:
    def __init__(self, pairing):
        address = urlsplit(pairing["endpoint"])
        assert address.scheme == "wss" and address.hostname and address.path == "/companion" and not address.query
        # Exact CA arrives over isolated private operator IPC; this simulated peer
        # is not evidence for the native client's separate out-of-band SPKI check.
        certificate = ssl.DER_cert_to_PEM_cert(base64.b64decode(pairing["caCertificate"], validate=True))
        context = ssl.create_default_context(cadata=certificate)
        # Connect to the endpoint returned by native operator IPC. A running
        # Cockpit may bind its LAN address rather than the loopback interface.
        self.socket = context.wrap_socket(socket.create_connection((address.hostname, address.port), timeout=3), server_hostname=address.hostname)
        self.buffer = bytearray()
        key = base64.b64encode(os.urandom(16)).decode()
        self.socket.sendall((f"GET /companion HTTP/1.1\r\nHost: {address.netloc}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Protocol: {PROTOCOL}\r\n\r\n").encode())
        while b"\r\n\r\n" not in self.buffer:
            chunk = self.socket.recv(4096)
            if not chunk:
                raise RuntimeError("WSS upgrade closed unexpectedly")
            self.buffer.extend(chunk)
            assert len(self.buffer) <= 32768, "Unbounded handshake"
        header, tail = self.buffer.split(b"\r\n\r\n", 1)
        self.buffer = bytearray(tail)
        lines = header.decode("ascii").split("\r\n")
        fields = {name.lower(): value.strip() for name, value in (line.split(":", 1) for line in lines[1:])}
        expected = base64.b64encode(hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
        assert lines[0].startswith("HTTP/1.1 101 ") and fields["sec-websocket-accept"] == expected and fields["sec-websocket-protocol"] == PROTOCOL

    def exact(self, size):
        while len(self.buffer) < size:
            chunk = self.socket.recv(min(8192, size - len(self.buffer)))
            if not chunk:
                raise RuntimeError("WSS peer closed unexpectedly")
            self.buffer.extend(chunk)
        result = bytes(self.buffer[:size])
        del self.buffer[:size]
        return result

    def frame(self):
        first, second = self.exact(2)
        assert first & 0x80 and not first & 0x70 and not second & 0x80, "Unexpected fragmented/masked server frame"
        size = second & 0x7f
        if size == 126:
            size = struct.unpack("!H", self.exact(2))[0]
        elif size == 127:
            size = struct.unpack("!Q", self.exact(8))[0]
        assert size <= FRAME_BYTES, "Server frame exceeded budget"
        payload = self.exact(size)
        opcode = first & 15
        if opcode == 9:
            self.socket.sendall(encoded_frame(payload, 10))
            return self.frame()
        assert opcode == 1, "Expected bounded JSON text frame"
        return json.loads(payload)

    def request(self, value):
        self.socket.sendall(encoded_frame(value))
        result = self.frame()
        if result.get("type") != "transfer-start":
            return result
        assert 0 < result["bytes"] <= TRANSFER_BYTES
        transferred = bytearray()
        index = 0
        while True:
            chunk = self.frame()
            assert chunk["id"] == result["id"]
            if chunk["type"] == "transfer-end":
                break
            assert chunk["type"] == "transfer-chunk" and chunk["index"] == index
            transferred.extend(base64.b64decode(chunk["base64"], validate=True))
            assert len(transferred) <= result["bytes"]
            index += 1
        assert len(transferred) == result["bytes"] and "sha256:" + hashlib.sha256(transferred).hexdigest() == result["sha256"]
        return json.loads(transferred)

    def close(self):
        self.socket.close()


class Peer:
    def __init__(self, service, name):
        self.name = name
        pairing = json.loads(operator(service, "companion_pair_offer")["pairing"]["manualPayload"])
        self.socket = Socket(pairing)
        reply = self.socket.request(dict(type="pair", secret=pairing["secret"], companionId=name, name=name))
        assert reply["ok"], reply
        operator(service, "companion_approve", requestId=reply["requestId"], companionId=name)
        paired = self.socket.request(dict(type="pair-status", requestId=reply["requestId"], secret=pairing["secret"]))
        assert paired["ok"] and paired["hostId"] == pairing["hostId"] and paired["companionId"] == name
        assert self.socket.request(dict(type="auth", token=paired["token"]))["ok"]
        self.lock = threading.Lock()
        self.stopped = threading.Event()
        self.paused = threading.Event()
        self.failure = None
        self.opened = None
        self.baseline_session = None
        self.sequence = 0
        self.heartbeat = 0
        self.thread = threading.Thread(target=self.renew, daemon=True)
        self.thread.start()

    def renew(self):
        while not self.stopped.wait(0.2):
            if self.paused.is_set():
                continue
            with self.lock:
                if self.opened is None:
                    continue
                self.heartbeat += 1
                try:
                    result = self.socket.request(self.message("heartbeat", sequence=str(self.heartbeat)))
                    if not result['ok'] and result.get('error') == 'Session is obsolete; explicitly reconnect.':
                        self._open_locked(self.instance, self.publication)
                    else: assert result['ok'],result
                except Exception as error:
                    self.failure = error
                    return

    def message(self, kind, **fields):
        return dict(version=1, type=kind, **{key: self.opened[key] for key in ["clientId", "sessionId", "generation", "publicationHash"]}, **fields)

    def _open_locked(self, instance, publication):
        self.baseline_session = None
        result=self.socket.request(open_request(instance,publication))
        assert result['ok'],result
        self.opened=result;self.sequence=self.heartbeat=0
        controls=json.loads(publication['canonicalDocument'])['ui']['controls']
        values={control['id']:False if control['kind']=='button' else control.get('fallback',-1) for control in controls}
        assert self.socket.request(self.message('baseline',sequence='0',values=values))['ok']
        self.baseline_session = self.opened['sessionId']

    def open(self, instance, publication):
        with self.lock:
            self.instance,self.publication=instance,publication
            self._open_locked(instance,publication)

    def input(self, changes):
        with self.lock:
            assert self.failure is None, self.failure
            self.sequence += 1
            result = self.socket.request(self.message("input", sequence=str(self.sequence), changes=changes))
            assert result["ok"], result

    def ready_session(self):
        # The same lock spans open and the real neutral-baseline acknowledgement.
        # A received session-open reply alone cannot witness usable native input.
        with self.lock:
            assert self.failure is None, self.failure
            if self.opened is None or self.baseline_session != self.opened['sessionId']:
                return None
            return {key: self.opened[key] for key in ['clientId', 'sessionId', 'generation', 'controllerInstanceId', 'publicationHash']}

    def end(self):
        with self.lock:
            if self.opened:
                result = self.socket.request(self.message("close"))
                assert result["ok"], result
                self.opened = None

    def close(self):
        self.stopped.set()
        self.thread.join(timeout=4)
        self.socket.close()


def operator(service, command, **payload):
    reply = service.request(command, companion=payload)
    assert reply["ok"], reply
    return reply["state"]["companions"]


def publish(service, publication):
    payload = json.dumps({key: publication[key] for key in ["canonicalDocument", "publicationHash", "assets"]}, separators=(",", ":")).encode()
    upload = operator(service, "companion_publish_begin", size=len(payload))["uploadId"]
    for offset in range(0, len(payload), 8192):
        operator(service, "companion_publish_chunk", uploadId=upload, offset=offset, bytes=list(payload[offset:offset + 8192]))
    operator(service, "companion_publish_commit", uploadId=upload)


wait_for = mapping.wait_for


def sample(publication):
    controls=json.loads(publication['canonicalDocument'])['ui']['controls']
    return [dict(controlId=next(control['id'] for control in controls if control['kind']==kind),value=value) for kind,value in [('button',True),('axis',.75),('hat',7)] if any(control['kind']==kind for control in controls)]


def axis_value(value):
    scaled=value*(32768 if value<0 else 32767)
    return math.ceil(scaled-.5) if scaled<0 else math.floor(scaled+.5)


def resources(service):
    result=[];offset=0
    while True:
        page=mapping.state(service,'profile_resources_list','profileResources',offset=offset,limit=128)
        assert page['offset']==offset and len(page['resources'])<=128
        result.extend(page['resources']);offset+=len(page['resources'])
        if offset>=page['total']:return result
        assert page['resources'],'Inventory paging made no progress'


def selected_resource(service,instance,require_current=True):
    for resource in resources(service):
        if resource['resourceType']!='companion':continue
        detail=mapping.state(service,'profile_resources_inspect','profileResources',resourceId=resource['id'],offset=0,limit=128)
        if any(item==dict(kind='companion-instance',value=instance) for item in detail['evidence']):
            assert detail['total']<=128,'Acceptance publication unexpectedly exceeds selected descriptor budget'
            # Retained descriptors can precede the collector's live baseline.
            # Let the caller's bounded wait admit only the complete current set.
            if require_current and not all(port['current'] for port in detail['ports']):
                return None
            return detail
    return None


def native_route(detail, instance):
    connections = detail['resource']['connections']
    if not connections:
        return None
    assert len(connections) == 1, 'Expected one exact native companion route'
    route = connections[0]['route']
    assert route['id'] == f'companion:{instance}', route
    if (route['transport'] == 'integration' and route.get('attributes', {}).get('preparationOnly') == 'paired-companion'
            and route['baselineReady'] is False and route['writable'] is False):
        return None
    assert route['transport'] == 'network', route
    generation = route['providerGeneration']
    assert isinstance(generation, str) and generation.isdecimal() and str(int(generation)) == generation and int(generation) > 0, route
    return route


def companion_checkpoint(service, configurations, peers):
    assert len(configurations) == len(peers)
    result = {}
    for peer, (instance, publication) in zip(peers, configurations):
        session = peer.ready_session()
        assert session is not None, 'The peer has no acknowledged neutral baseline'
        assert peer.name == instance and session['controllerInstanceId'] == instance and session['publicationHash'] == publication['publicationHash'], session
        detail = selected_resource(service, instance, require_current=False)
        assert detail is not None, f'The retained native companion {instance} disappeared'
        route = native_route(detail, instance)
        result[instance] = dict(session=session, resourceId=detail['resource']['id'], generation=int(route['providerGeneration']) if route else 0)
    return result


def wait_native_companions(service, configurations, peers, previous=None):
    assert len(configurations) == len(peers)
    def ready():
        complete = True
        for peer, (instance, publication) in zip(peers, configurations):
            session = peer.ready_session()
            if session is None:
                complete = False
            else:
                assert peer.name == instance and session['controllerInstanceId'] == instance and session['publicationHash'] == publication['publicationHash'], session
                if previous is not None and session['sessionId'] == previous[instance]['session']['sessionId']:
                    complete = False
            detail = selected_resource(service, instance, require_current=False)
            if detail is None:
                complete = False
                continue
            if previous is not None:
                assert detail['resource']['id'] == previous[instance]['resourceId'], 'Native companion identity changed during reconnect'
            if detail['resource']['attributes'].get('publicationHash') != publication['publicationHash']:
                complete = False
            if not all(port['current'] for port in detail['ports']):
                complete = False
            route = native_route(detail, instance)
            if route is None:
                complete = False
            elif route['baselineReady'] is not True or route['writable'] is not True:
                complete = False
            elif previous is not None and int(route['providerGeneration']) <= previous[instance]['generation']:
                complete = False
        return complete
    # Stop restores assignment ownership and invalidates the old sessions. The
    # peers must actually reopen/acknowledge a neutral baseline, and the native
    # collector must observe their replacement routes before the one new Apply.
    return wait_for(ready, 'The exact native companions did not reconnect with fresh neutral baselines')


def stop_and_wait_native_companions(service, configurations, peers, owner):
    previous = companion_checkpoint(service, configurations, peers)
    service.profiles('profile_stop')
    assert not service.request('profile_runtime_inspect', owner=owner)['ok']
    wait_native_companions(service, configurations, peers, previous)


def add_port(document,assignment,resource,logical,observed):
    descriptor=observed['descriptor']
    resource['ports'].append(mapping.port(logical,descriptor['contract'],descriptor['direction']))
    assignment['ports'].append(dict(profilePortId=logical,observedPortId=descriptor['id'],expectedContractHash=observed['contractHash']))


def companion_profile(service,configurations,read_inputs=True):
    document=mapping.blank('Unified WSS inputs');assignments=[];models={}
    for index,(instance,publication) in enumerate(configurations):
        detail=wait_for(lambda:selected_resource(service,instance),f'No native descriptor for {instance}')
        logical=f'panel{index}'
        resource=dict(id=logical,name=f'Panel {index}',kind='companion',required=False,ports=[])
        assignment=dict(resourceId=logical,sourceId=detail['resource']['id'],ports=[])
        models[instance]=dict(resource=resource,assignment=assignment,ports=detail['ports'],nodes={})
        for change in (sample(publication) if read_inputs else []):
            control=next(control for control in json.loads(publication['canonicalDocument'])['ui']['controls'] if control['id']==change['controlId'])
            kind=control['kind'];observed=next(port for port in detail['ports'] if port['descriptor']['id']==change['controlId'])
            add_port(document,assignment,resource,kind,observed)
            node=f'read{index}-{kind}';contract=observed['descriptor']['contract']
            document['processingNodes'].append(dict(id=node,name=node,operation=dict(kind='identity'),inputs=[mapping.port('input',contract,'input')],outputs=[mapping.port('value',contract,'output')]))
            document['bindings'].append(dict(id=f'bind{index}-{kind}',**{'from':dict(nodeId=logical,portId=kind),'to':dict(nodeId=node,portId='input')}))
            models[instance]['nodes'][kind]=node
        document['resources'].append(resource);assignments.append(assignment)
        document['companionAssignments'].append(dict(resourceId=logical,publicationHash=publication['publicationHash']))
    return document,assignments,models


def reading(service,owner,node):
    page=mapping.inspect(service,owner,node)
    value=next(port for port in page['ports'] if port['direction']=='output')['sample']
    return value


def expected(publication):
    return {next(control['kind'] for control in json.loads(publication['canonicalDocument'])['ui']['controls'] if control['id']==change['controlId']):(axis_value(change['value']) if isinstance(change['value'],float) else change['value']) for change in sample(publication)}


def expected_baseline(publication):
    controls = {control['id']: control for control in json.loads(publication['canonicalDocument'])['ui']['controls']}
    result = {}
    for change in sample(publication):
        control = controls[change['controlId']]
        value = False if control['kind'] == 'button' else control.get('fallback', -1)
        result[control['kind']] = axis_value(value) if control['kind'] == 'axis' else value
    return result


def exact_readings(service,owner,model,values):
    return all(reading(service,owner,model['nodes'][kind])==dict(status='known',value=dict(kind='scalar',value=value)) for kind,value in values.items())


def main():
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('--service',type=Path,required=True);parser.add_argument('--output',type=Path);args=parser.parse_args()
    flight=json.loads((ROOT/'scripts/fixtures/compiled-flight-publication.json').read_text())
    racing=json.loads((ROOT/'scripts/fixtures/compiled-racing-publication.json').read_text())
    # Installation identity must differ from the portable racing panel ID.
    configurations=[('flight-left',flight),('flight-right',flight),('racing-peer',racing)]
    evidence=dict(qualification=False,virtualReportsSent=False,driverLayoutsChanged=False,nativeClientPinQualification=False,physicalGameQualification=False,peers='three simulated peers on real loopback pinned-CA WSS',checks=[])
    with tempfile.TemporaryDirectory(prefix='osg-profile-companions-') as temporary:
        directory=Path(temporary).resolve();service=mapping.Service(args.service.resolve(),directory);peers=[]
        try:
            with socket.socket() as probe:probe.bind(('127.0.0.1',0));port=probe.getsockname()[1]
            operator(service,'companion_enable',address='127.0.0.1',advertisedHost='127.0.0.1',port=port,discovery=False)
            publish(service,flight);publish(service,racing)
            for instance,publication in configurations:
                peer=Peer(service,instance);peers.append(peer)
                operator(service,'companion_assign',companionId=instance,instanceId=instance,publicationHash=publication['publicationHash']);peer.open(instance,publication)
            document,assignments,models=companion_profile(service,configurations)
            saved=mapping.save(service,document,assignments)
            copied=service.profiles('profile_duplicate',id=saved['id'],name='Portable Copy')['document']
            assert service.profiles('profile_assignments_get',id=copied['id'])['assignments']==[]
            assert not any(instance in json.dumps(copied) for instance,_ in configurations),'Portable profile leaked local instance identity'
            owner=mapping.apply(service,saved)
            for peer,(_,publication) in zip(peers,configurations):peer.input(sample(publication))
            for instance,publication in configurations:wait_for(lambda:exact_readings(service,owner,models[instance],expected(publication)),f'Actual native typed values for {instance} did not arrive')
            evidence['checks'].append('one real applied profile receives three isolated compiled-panel WSS sources and exact native button/axis values through observed contract/hash pins')
            before_disconnect=companion_checkpoint(service,configurations[:1],peers[:1])
            peers[0].end()
            wait_for(lambda:reading(service,owner,models['flight-left']['nodes']['button'])['status']!='known','Closed optional peer retained a Known graph input')
            assert exact_readings(service,owner,models['flight-right'],expected(flight))
            assert exact_readings(service,owner,models['racing-peer'],expected(racing))
            peers[0].open('flight-left',flight)
            wait_native_companions(service,configurations[:1],peers[:1],before_disconnect)
            wait_for(lambda:exact_readings(service,owner,models['flight-left'],expected_baseline(flight)),'Reconnected peer did not supply a fresh neutral baseline under the same owner')
            assert mapping.inspect(service,owner)['owner']==owner
            peers[0].input(sample(flight))
            wait_for(lambda:exact_readings(service,owner,models['flight-left'],expected(flight)),'New peer input after neutral reconnect did not reach the existing owner')
            assert exact_readings(service,owner,models['flight-right'],expected(flight))
            assert exact_readings(service,owner,models['racing-peer'],expected(racing))
            stop_and_wait_native_companions(service,configurations,peers,owner)
            fresh=mapping.apply(service,saved);assert fresh!=owner
            peers[0].input(sample(flight));wait_for(lambda:exact_readings(service,fresh,models['flight-left'],expected(flight)),'Fresh explicit Apply did not acquire a new baseline')
            evidence['checks'].append('optional source close preserves independent branches; same-owner reconnect requires a fresh neutral baseline and new input without replay; explicit Stop/new Apply fences the old owner')
            service.profiles('profile_stop')
            mapping.retired_boundaries(service)
            operator(service,'companion_revoke',companionId='flight-left')
            retained=operator(service,'companion_status')['host']['instances']
            assert {row['instanceId'] for row in retained}=={'flight-right','racing-peer'}
            evidence['checks'].append('retired recording/feedback start boundaries rejected and revocation preserves the other paired instances')
            for peer in peers:peer.close()
            peers.clear();operator(service,'companion_disable')
        finally:
            for peer in peers:peer.close()
            service.close()
        service=mapping.Service(args.service.resolve(),directory)
        try:
            status=operator(service,'companion_status')
            assert not status['listener']['enabled'] and all(not item['armed'] for item in status['host']['instances'])
            assert service.profiles('profile_status')['profileSession']['owner'] is None
            assert service.profiles('profile_export',id=saved['id'])['document']==saved
            evidence['checks'].append('restart keeps offline intended descriptors/profile document and leaves listener/input/output ownership stopped')
        finally:service.close()
    if args.output:args.output.parent.mkdir(parents=True,exist_ok=True);args.output.write_text(json.dumps(evidence,indent=2)+'\n',encoding='utf-8')
    print(json.dumps(evidence,indent=2))


if __name__=='__main__':main()
