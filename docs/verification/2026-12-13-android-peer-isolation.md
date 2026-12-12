# Android Companion peer isolation, 13 December 2026

This check contributes to [#37](https://github.com/opensimgear/cockpit/issues/37)
and [#195](https://github.com/opensimgear/cockpit/issues/195). It uses the two
real Android application processes and an isolated Cockpit gateway. No game,
virtual output driver, physical controller or production settings are involved.

## Scope

Two fresh Android 14 API 34 arm64 emulators (build UE1A.230829.019)
used independent application data and protected pairing records. Both
installations used the same development APK from the
[earlier mobile qualification](../../tests/companion-mobile/README.md).
The Linux gateway came from the integration based on `70a26035`.
These results apply to the following binaries.

| Artifact | SHA-256 |
| --- | --- |
| Android debug APK | `988b33e64842d68a5491ae75427e8ddccac98258f4a6bfe98236fa74cf1eb114` |
| Linux arm64 debug gateway | `767eefbca427e880208ec4ef7cc7036b9b9750795bb1daddb580bc83e20e8eb0` |

Both clients authenticate separately to one loopback WSS endpoint and
receive distinct assignments of the same compiled flight panel. The test
drives real touch events through each debug WebView. The Linux fixture
returns only comparisons and phase markers to the runner. Pairing codes
are short lived and stay out of the results.

Both fresh runs passed all 11 checks. The second exchanged the AVD roles
and repeated the same process loss, reconnect and revocation sequence.
An earlier development run failed while requesting the first pairing offer.
The cause remained unconfirmed. The runner now checks listener readiness
and reports a bounded failure category without including a pairing payload.

## What the test checks

1. Applying a single profile with two independent optional sources retires
   both old sessions. Each client explicitly starts with a neutral baseline.
   A touch on A changes its button and calibrated axis without changing B.
2. The runner stops process A with a live input. The profile withdraws A's
   samples. B retains the same session ID, generation and client epoch
   across multiple lease intervals. B accepts a new touch before A restarts.
3. A reopens with its protected pairing. Explicit Start gives it a new
   session ID and neutral input while B retains its active values. Wire
   generation counters are local to each session. The profile owner stays
   unchanged. Independent revocation is rejected while that owner is active.
4. Explicit profile Stop retires both routes. The two clients rearm their
   standalone assignments. Revoking A while its button is active removes
   that credential and input. B remains armed under its existing standalone
   session and accepts a new button and axis value of 0.75. An explicit
   Disconnect then clears B's inputs.

The profile stage checks actual graph samples. The standalone stage checks
the native host's accepted wire values. The test keeps ownership rules intact.
It cannot establish physical mobile support, Wi-Fi behavior, signed upgrades,
mixed-platform load or simulator output.

## Repeat

Use the [private mobile fixture setup](../../tests/companion-mobile/README.md)
for the isolated gateway, Android build and dedicated ADB server. Start two
separate headless test AVDs with unused emulator ports, distinct names
beginning with `osg-` and paths under `.research/`. Neither may have
Companion installed. Run from the checkout with Docker targeting the test VM.
Use a scratch directory inside the guest's `.research/` tree.

```sh
node tests/companion-mobile/android-emulator.mjs \
  --serial emulator-5578 --peer emulator-5580 --adb-port 5197 \
  --apk "$APK" --container "$CONTAINER" --vm-source /test/.research/cockpit \
  --vm-scratch /test/.research/peer-scratch \
  --service /test/.research/target/debug/osg-gateway-service
```

The runner removes its fresh installations and temporary forwards.
Omit `--peer` to run the original single-emulator lifecycle test.
Cold launches run asynchronously to keep the surviving client's relay
responsive. A synchronous ADB start originally stalled that relay and
caused the survivor to time out.
