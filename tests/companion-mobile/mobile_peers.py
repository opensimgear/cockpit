"""One gateway, two authenticated mobile installations, one read-only profile."""
import json
import sys


def qualify(server, companion, publication, call, reply):
    instances = ('flight-left', 'flight-right')
    clients = {}
    configurations = [(instance, publication) for instance in instances]
    owner = models = None
    initial = {}
    neutral = companion.expected_baseline(publication)
    active = dict(button=True, axis=companion.axis_value(0.75))
    wire_neutral = {item['id']: (False if item['kind'] == 'button' else item['fallback'])
                    for item in json.loads(publication['canonicalDocument'])['ui']['controls']}
    wire_active = {**wire_neutral, 'flight-input-0': True, 'flight-input-2': 0.75}

    def host():
        return call('status')['host']

    def status():
        snapshot = host()
        rows = {item['instanceId']: item for item in snapshot['instances']}
        result = []
        for instance in instances:
            current = rows.get(instance, {})
            if current:
                assert current['companionId'] == clients[instance]
                assert current['publicationHash'] == publication['publicationHash']
            sample = 'pending'
            if owner:
                model = models[instance]
                if companion.exact_readings(server, owner, model, neutral):
                    sample = 'neutral'
                elif companion.exact_readings(server, owner, model, active):
                    sample = 'active'
                elif all(companion.reading(server, owner, node)['status'] != 'known'
                         for node in model['nodes'].values()):
                    sample = 'detached'
                else:
                    sample = 'transition'
            else:
                values = current.get('values')
                if not current.get('armed') and not values:
                    sample = 'detached'
                elif values == wire_neutral:
                    sample = 'neutral'
                elif values == wire_active:
                    sample = 'active'
            identity = (current.get('sessionId'), current.get('generation'))
            previous = initial.get(instance)
            # Wire generations are local to a session. Each new session
            # receives a unique ID and starts its own generation counter.
            fresh = bool(previous and current.get('armed') and identity[0]
                         and identity[0] != previous[0] and int(identity[1]) > 0)
            result.append(dict(
                paired=any(item['companionId'] == clients.get(instance) for item in snapshot['clients']),
                armed=current.get('armed', False), connected=current.get('connected', False),
                sameSession=previous == identity, freshSession=fresh, sample=sample))
        return result

    try:
        assert call('status')['listener']['enabled']
        reply(ready=True)
        for line in sys.stdin:
            command = line.strip()
            if command == 'exit':
                return
            if command == 'offer':
                response = server.request('companion_pair_offer', companion={'kind': 'mobile'})
                if not response['ok']:
                    # Categorize the failure without printing credentials or the payload.
                    text = str(response.get('error', '')).lower()
                    print('Pairing offer failed:', next((category for category in
                          ('listener', 'bind', 'budget', 'store', 'busy', 'timeout', 'approval',
                           'unknown', 'port', 'private', 'host', 'qr') if category in text), 'other'),
                          file=sys.stderr)
                    raise RuntimeError('No pairing offer')
                offer = response['state']['companions']['pairing']
                reply(code=offer['code'], endpoint=json.loads(offer['manualPayload'])['endpoint'])
                continue
            if command == 'assign':
                instance = instances[len(clients)]
                new, = [c for c in host()['clients'] if c['companionId'] not in clients.values()]
                assert new['kind'] == 'mobile'
                clients[instance] = new['companionId']
                call('assign', companionId=clients[instance], instanceId=instance,
                     publicationHash=publication['publicationHash'])
                reply(assigned=True)
                continue
            if command == 'apply':
                assert len(set(clients.values())) == 2 and owner is None
                document, assignments, models = companion.companion_profile(server, configurations)
                assert len({item['sourceId'] for item in assignments}) == 2
                saved = companion.mapping.save(server, document, assignments)
                # The two client UIs must reconnect while the host acquires fresh baselines.
                reply(pending=True)
                owner = companion.mapping.apply(server, saved)
                continue
            if command == 'checkpoint':
                assert not initial
                for item in host()['instances']:
                    assert item['armed'] and item['connected'] and item['sessionId']
                    initial[item['instanceId']] = (item['sessionId'], item['generation'])
                assert set(initial) == set(instances) and len({session for session, _ in initial.values()}) == 2
            elif command == 'check-ownership':
                assert owner
                denied = server.request('companion_revoke', companion={'companionId': clients[instances[0]]})
                assert not denied['ok'] and 'active profile owns' in str(denied.get('error', ''))
            elif command == 'stop':
                assert owner
                server.profiles('profile_stop')
                owner = models = None
                initial.clear()
            elif command == 'revoke':
                assert not owner
                call('revoke', companionId=clients[instances[0]])
                assert {c['companionId'] for c in host()['clients']} == {clients[instances[1]]}
            elif command != 'state':
                raise ValueError('Unexpected peer command')
            if owner:
                assert companion.mapping.inspect(server, owner)['owner'] == owner
            reply(peers=status())
    finally:
        if owner is not None:
            server.profiles('profile_stop')
