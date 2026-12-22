# Media Player

The SplashOS media player and media centre, written in Rust with GTK 4 and
libadwaita. It plays with [mpv](https://mpv.io) (libmpv), as Celluloid does,
so it plays what mpv plays; the window follows GNOME's design.

- **Home**: what you were watching, new videos, your music.
- **Videos** and **Music** from your Videos and Music folders; albums are
  folders.
- **YouTube**: search and watch, through yt-dlp. Nothing is sent before you
  search. Sign in to Google in Settings, under Accounts, and your
  recommendations and subscriptions are here and on Home.
- **Player**: controls that go away by themselves, a playlist beside the
  picture, subtitles (also from a file you drop on it), audio tracks,
  chapters, speed, repeat, shuffle, pictures of the film.
- Goes on where you stopped, decodes on the graphics card, and is there for
  the media keys and the shell (MPRIS).

Its settings are in Settings, under Apps.

Not there yet: film posters and descriptions, playlists you can save, telling
YouTube what you watched.

## The Google account

Google's API gives no recommendations, so this works as in Grayjay: you sign
in on Google's own page, and Media Player reads youtube.com with that session,
as a browser does. When YouTube changes its pages, `src/account.rs` has to
follow. The page comes from Surf (`surf-browser --sign-in`); only YouTube's
cookies are kept, in `~/.local/share/splashos/accounts/google.cookies`,
readable for you alone but not encrypted. Searching and playing do not use
them.

| Key | |
|-----|---|
| Space | play, pause |
| Left, Right | 10 seconds back, on |
| Up, Down | louder, softer |
| F, F11 | full screen |
| Escape | leave full screen |
| Page Up, Page Down | the one before, the next |
| M, C, P | sound off, next subtitles, playlist |
| `[`, `]` | slower, faster |
| `,`, `.` | one picture back, on |

| File | What |
|------|------|
| `src/mpv.rs` | libmpv: options, commands, events, drawing |
| `src/video.rs` | the widget with the picture |
| `src/player.rs` | the player: controls, playlist, menus |
| `src/home.rs` | the media centre |
| `src/library.rs` | the files in Videos and Music, and their pictures |
| `src/account.rs` | recommendations and subscriptions |
| `src/web.rs` | YouTube, through yt-dlp |
| `src/history.rs` | where you stopped |
| `src/prefs.rs` | the settings |
| `src/mpris.rs` | media keys and the shell |
| `src/gui.rs` | the window |

## Building

```sh
cargo build --release
```

Needs GTK 4.12+, libadwaita 1.5+ and libmpv (mpv 0.37+). On SplashOS that
libadwaita is [SplashAdwaita](https://github.com/MVDW-SplashOS/SplashAdwaita),
which the glass of the controls comes from. It runs `ffmpeg` for pictures of
films, `yt-dlp` and `curl` for YouTube.

`packaging/` is the SplashBuilder recipe. `.github/workflows/package.yml`
publishes the source tarball with the vendored crates as `v<version>`. For
`configuration/upstream-sources.yml`:

```yaml
splash_player:
  url: "https://github.com/MVDW-SplashOS/SplashPlayer/releases/download/v{VERSION}/splash_player-{VERSION}.tar.xz"
  subdir: true
```

## Tests

```sh
cargo test --lib
env -u WAYLAND_DISPLAY GDK_BACKEND=x11 dbus-run-session -- xvfb-run -a cargo test --test gui
```

The GUI test opens the real window and plays small files that ffmpeg makes;
without unsetting `WAYLAND_DISPLAY` it would open on your own desktop.
`SPLASH_SHOTS=<dir>` saves pictures of it.

## License

GPL-3.0-or-later.
