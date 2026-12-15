# Playing over a LAN or VPN

OpenBF can host a battle for up to 16 players on one network, or over a
VPN such as Tailscale, ZeroTier or WireGuard. Bots fill the remaining places.
Every player sets up the game from their own copy, as usual.

## 1. Everyone runs the same version

All players, **the host included**, need the same OpenBF release. The game
refuses to connect two different builds and names both.

1. Update the launcher (the update banner on **Play**). Everyone should see
   the same version in **Options > Updates**.
2. After an update, restart OpenBF and press **Play**. Play brings the built
   game up to date by itself, unless the launcher says **Update needs a
   rebuild**: then press **Rebuild game** first.

If you build from source, everyone builds the same commit of the public
repository with no local changes under `engine/crates`. A build with local
changes has an id ending in `+` and a hash, and nobody else matches it.

Different copies of the games can play together. The host offers every map
that all players have. Each map is checked when it loads. If one player's
copy plays that map differently, that player goes back to the lobby with a
message naming the map, and the others continue.

## 2. Check the connection (optional, one minute)

Before your first game, run this check between two machines from a terminal,
in your OpenBF folder (on macOS, the folder that holds `OpenBF.app`). Start
the host first.

Linux and macOS:

```bash
# on the host
openbf_data/game/openbf --net-host --map bf2_kas2 --seconds 30
# on the guest (the host's LAN or VPN address)
openbf_data/game/openbf --net-join 100.101.102.103 --seconds 30
```

Windows (Command Prompt or PowerShell), first on the host, then on the guest:

```bat
openbf_data\game\openbf.exe --net-host --map bf2_kas2 --seconds 30
openbf_data\game\openbf.exe --net-join 100.101.102.103 --seconds 30
```

`--map bf2_kas2` (Kashyyyk) works with any build. The host picks the map; the
guest takes it from the host.

Both sides print the ping and the hash checks while the round runs, and count
the 30 seconds from the moment the round starts. The last line is the
verdict:

- **`PASS: N hash checks, 0 desyncs`**: the two builds play the same game.
- **`FAIL: ...`** (exit status 1): the line says why. Nothing was compared
  when the other side never connected or the round never started (check the
  address and the firewall), the host refused the build, the copies of the
  map play differently, or a desync was found.

## 3. Host a game

1. Choose a profile, then **Multiplayer → LAN: Host Game**.
2. Set the maximum players, cheats and awards:
   - **Cheats** are Off, or a list of the cheats players may switch on for
     themselves.
   - **Awards** turns everyone's earned awards on or off.
3. The Host page lists your addresses. Tell your friends the right one:
   - the **100.x** address on Tailscale;
   - the LAN address on the same network;
   - on **ZeroTier** or a WireGuard tunnel that does not carry all your
     traffic, your VPN address. The Host page may not show it: read it in the
     VPN app (`zerotier-cli listnetworks`, `wg show`, or `ip addr` /
     `ipconfig`).
4. On Windows, the firewall asks about the game, `openbf.exe`. Allow it on
   **Private** networks (add **Public** only if your VPN counts as a public
   network).
5. Build the playlist on the Instant Action screen. Guests see it update as
   you edit it. Then start.
   - Everyone goes to the loading screen together. Only the host can skip
     it, the same way as in single player (press the skip button twice
     within 3 seconds), and the skip ends the loading screen for every
     player. Guests cannot skip. When the slowest player has loaded, every
     screen goes to the battle at the same moment, skipped or not.
6. The player list (top right) shows everyone's ping, team and whether they
   are ready. Press **Square** (Xbox **X**, keyboard **Space**) to move into
   it, **Up / Down** to pick a player, and **Accept** twice to remove one.
   **Back** cancels, then leaves the list, as Square does. With a mouse, use
   the **Kick** buttons and **Hide** / **Players**. Guests can open the list
   too, without Kick.

## 4. Join a game

1. Choose a profile, then **Multiplayer → LAN: Join Game**.
2. Games on your network appear in the list.
3. Over Tailscale or WireGuard, games are not listed. Type the host's address
   (an IP, a Tailscale name, or `address:port`) under **Join by address**.
4. **Test connection** shows the ping and whether your build matches before you
   join.
5. You can join while a round is running: the game catches up and you spawn
   in.

## In a battle

- **There is no pause in multiplayer.** The pause menu opens over the running
  battle, and your soldier stands still while it is open.
- **Hold Select (View) or Tab** for the scoreboard, which includes everyone's
  ping.
- **F7** shows the network meter: ping, input delay, connection health and
  quality.
- **Names** show over other players' heads only when you can see them.
- **Cheats:** the host switches cheats for anyone. Players can switch only the
  cheats the host allows. `slow` is not available in multiplayer.
- **Leaving:** a player who leaves is replaced by a bot where they stood. They
  can reconnect into their place within 90 seconds. If the host leaves, the
  round ends for everyone.
- **Next round:** after each round, everyone sees their own stats. The playlist
  continues when every player is ready.

## Latency

- Your own movement, aiming and shots respond immediately.
- Hits are judged against what you saw when you fired.
- Other players' actions and hit markers arrive one round trip later. On a LAN
  that is a tick or two; on a VPN in the same region it is under about 100 ms.

## Troubleshooting

| Problem | What to do |
|---|---|
| **"The host runs a different openbf build"** | Everyone, the host included, updates to the same release, restarts OpenBF and starts the game with **Play** (pressing **Rebuild game** if the launcher asks). From source: the same commit, with no local changes. |
| **No answer from the host** | Check the address and the host's firewall. Make sure the host has started hosting. |
| **"Your copy of a map plays differently"** | That map stays playable for the others. Pick another map for mixed groups. |
| **A desync message** | The game rejoins on its own. If the host's game was the one out of sync, it corrects itself and everyone plays on ("The host's game was corrected"); if that happens twice in one round, the round ends and everyone goes to the results. A report is saved in the game's `openbf_data/` folder (see [install.md](install.md#where-your-files-are)). Please attach it to an issue. |
