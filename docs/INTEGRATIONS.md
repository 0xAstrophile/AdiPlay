# AdiPlay integrations (items 8, 10-14)

Everything lives in **Settings**, after "Data & backup". The rule: no
placeholder buttons - every button runs a real protocol and the status
line shows the real result or error. Anything not yet proven on your
device is not claimed to work. The app UI is in Indonesian; button labels
below are quoted as they appear.

## 8. LAN sync, encrypted export, optional relay

- **LAN host**: "Buat kode pasangan & host LAN" opens a host on your
  local network (port 38476 when free) for 10 minutes. Another device
  enters the address + 8-character code and taps "Ambil dari LAN"; the
  result is merged into the library. Five wrong codes stop the host.
- **Encrypted file**: export/import use a password (min. 6 characters,
  never stored on disk). Envelope: JSON with PBKDF2-HMAC-SHA256
  (120,000 iterations), an HMAC-SHA256-CTR keystream, encrypt-then-MAC.
  A wrong password or a modified file is rejected (MAC mismatch).
- **Optional relay**: your own endpoint that accepts a `PUT` of the
  encrypted envelope and returns it on `GET` of the same URL. The relay
  never sees plaintext. HTTPS is required; HTTP is allowed only for
  localhost / private LAN addresses.
- Last.fm/AudD secrets are **never** included in export or sync.

## 10. Declarative JSON themes

Files `themes/*.json` in the data folder, colors only:

```json
{
  "name": "Senja Contoh",
  "light": false,
  "colors": { "bg": "#141017", "panel": "#1d1622", "card": "#261d2e",
              "card2": "#342842", "text": "#f7f2fa", "muted": "#b9a8c9",
              "accent": "#ffb454", "line": "#342842" }
}
```

Colors may be partial (the rest fall back to defaults), `#RRGGBB` or
`#RGB`. Code-like keys (`script`, `css`, `url`, ...) are rejected; an
invalid color is rejected with a per-file message and the previous theme
stays active. Text/panel contrast below 3:1 shows a warning. Picking a
built-in light/dark/accent theme disables the active JSON theme.

## 11. Discord Rich Presence (your Client ID)

Enter the Client ID of **your own** Discord application (Developer
Portal > New Application > General Information; 17-20 digits). AdiPlay
ships no built-in ID. It connects over Discord's local IPC
(`discord-ipc-0..9`, named pipe on Windows, Unix socket on Linux);
Discord desktop must be open. The activity carries title, artist,
paused state, and start/end timestamps while playing. The large-image
asset key from your application's Art Assets is optional.

## 12. Last.fm (your key, secure session)

Enter **your own** API key + shared secret (last.fm/api/account/create),
save, then "Hubungkan Last.fm": the browser opens the official approval
page, approve there, come back and tap "Selesai, ambil sesi". Your
Last.fm password is never asked for or stored. The shared secret +
session key live in the `secrets.enc` vault: **DPAPI** on Windows (bound
to your Windows account); on Linux, encrypted with a separate `0600` key
file (protects a single copied file, not against the same OS user - the
UI says so too). Scrobbling follows Last.fm's rules: track longer than
30 seconds and played at least half its duration or 4 minutes;
now-playing is sent when a track starts. "Hapus semua rahasia vault"
deletes the Last.fm + AudD secrets together.

## 13. DLNA & Chromecast (only what answers)

- Real discovery: SSDP M-SEARCH (DLNA MediaRenderer) + mDNS
  `_googlecast._tcp` (Chromecast), in parallel for about 4 seconds. An
  empty list means nothing answered on that network; there are no
  invented devices.
- DLNA: the device description is fetched, `AVTransport` is located,
  then SOAP `SetAVTransportURI` (DIDL-Lite) + `Play`; pause/resume/stop
  via SOAP; status from `GetTransportInfo`.
- Chromecast: Cast v2 over TLS (hand-rolled protobuf), `LAUNCH` of the
  Default Media Receiver `CC1AD845`, media `LOAD`, heartbeat,
  pause/resume/stop. The device's self-signed certificate is verified
  TOFU: its SHA-256 fingerprint is recorded on first connect and checked
  afterwards; a change is rejected (with a button to forget the record
  if the device was replaced/reset).
- The track is served to the device through a random-token LAN URL that
  only lives while casting is active (Range proxy to the local server).
  The offered format is `audio/mp4`; if the device rejects the format or
  URL, its error is shown as-is.
- **Evidence limit**: the protocols are tested against local mocks
  (SOAP renderer, mDNS packet, Cast protobuf, mock Discord IPC). Sound
  on your physical TV/Chromecast is not proven until you try it; the UI
  status only claims what the device answered (e.g. `playerState`,
  transport state).

## 14. Recognize a song from the microphone (AudD, your token)

**Your own** AudD token (audd.io) is stored in the same vault.
"Dengarkan & kenali lagu" records the default microphone for 8 seconds
(cpal), downmixes to mono 44.1 kHz WAV, then POSTs multipart to
`https://api.audd.io/`. The artist/title result is shown and can be
searched in AdiPlay directly. Silence / no microphone / wrong token
produce a clear error, never an invented result. The recording is only
sent to AudD when that button is tapped.

## Tests

`cargo test integrations::` - 17 tests: HMAC/PBKDF2 vectors, encrypted
export roundtrip + tamper, LAN host/client + wrong code, relay mock
PUT/GET, theme valid/invalid/contrast, vault not plaintext, Discord
frame + mock IPC, Last.fm signature + scrobble rules, SSDP/DLNA
description parsing + SOAP mock renderer, Chromecast mDNS parsing, Cast
protobuf + LOAD payload, AudD WAV/downmix/multipart/parsing.
