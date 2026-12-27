# Media

Videos, music and pictures on SplashOS, written in Rust with GTK 4 and
libadwaita. It plays with [mpv](https://mpv.io) (libmpv), as Celluloid does,
so it plays what mpv plays; the window follows GNOME's design.

- **Home**: what you viewed last, the last thing large, to go on with. Symbols
  say where something is from (this computer, YouTube) and what it is.
  Right-click removes it from the history.
- **Online**: search YouTube for videos, channels and playlists, by date, length
  and order; more comes as you scroll. A channel has a page of its own: its
  videos, Shorts, streams and playlists, and a search in it. Sign in to Google
  in Settings, under Accounts, or on youtube.com in your default browser, and
  your recommendations, what is new from your
  subscriptions, the channels you follow and your playlists are here.
- **Gallery**: the videos, music and pictures of your folders (an album is a
  folder), and your playlists.
- **Playlists**: on this computer, with files and online videos together, or on
  YouTube. Right-click something for "Add to Playlist…"; drag the rows of a
  playlist to order it. Those on this computer are `.m3u8` files in
  `Music/Playlists`, which other players read too. New ones on YouTube are
  private.
- **Pictures**: zoom, turn, slideshow, and the other pictures of the folder.
  The details show the words the search finds a picture by: what is seen in it,
  and tags of your own, which can be added there (`src/tags.rs`).
  Hold the pointer (or a finger) on something in a picture and it comes off
  it. Or draw around it with the button down, for a part of something, for
  more things together, or when holding takes the wrong one; from close by, or
  with a finger, hold for a moment before drawing. Then copy it, save it
  without its background, drag it into another window, or look it up online.
  It is found on this computer (`splash-cut` of SplashOCR, `src/lift.rs`); only
  looking it up sends it anywhere, to Google Lens.
  Text in a picture is selected as any other, by dragging over it. With the
  right button: copy it, search for it, or translate it, which puts the
  translation in its place in the picture. [SplashOCR](https://github.com/MVDW-SplashOS/SplashOCR)
  reads the picture that is shown, on this computer. What it read is kept with
  the file, for the next time and for a search. A paused video works the same.
  PNG, JPEG, TIFF, SVG and moving GIFs by itself, and what ffmpeg knows:
  WebP, AVIF, HEIC.
- **Player**: controls that go away by themselves, what comes next beside the
  picture, the cover for music, subtitles (also from a file you drop on it), audio tracks,
  chapters (the name of the one that plays above the seek bar, and of the one
  below the pointer), speed, repeat, shuffle, pictures of the film.
- **SponsorBlock**: what other viewers marked as a sponsor in a YouTube video is
  skipped, with a way back, and coloured in the seek bar. Intros, reminders to
  subscribe and other things can be too, in Settings.
- **Saving**: Ctrl+S gives the online video that plays to SplashOS Downloads,
  whose rules say where it goes and in what quality.
- Goes on where you stopped, decodes on the graphics card, and is there for
  the media keys and the shell (MPRIS).

Its settings are in Settings, under Apps.

Not there yet: film posters and descriptions, telling YouTube what you
watched, other online sources, changing pictures.

## The Google account

Google's API gives no recommendations, so this works as in Grayjay: you sign
in on Google's own page, and Media reads youtube.com with that session,
as a browser does. When YouTube changes its pages, `src/account.rs` has to
follow. The session comes from SplashOS's accounts service
(`com.splashos.Accounts`, in SplashSettings), which has only YouTube's cookies.
Without an account there, the cookies of youtube.com in your default browser
do, read with yt-dlp's own code (`yt_dlp.cookies`); nothing of other sites is
handed on. Searching, channels and playing do not use those: `src/youtube.rs`
asks YouTube as somebody who is not signed in.

Subtitles of online videos are the ones their makers wrote, and of the automatic
ones what was said and the languages you read.

When YouTube wants to see that you are "not a bot", yt-dlp gets the cookies of
your default browser (`--cookies-from-browser`; Surf, Firefox, Chrome,
Chromium, Brave, Edge, Vivaldi, Opera and some made from Firefox), until Media
closes. What you play is then played as you. A switch in its settings turns
both uses of your browser off.

What to skip comes from [SponsorBlock](https://sponsor.ajay.app), whose data its
users make (CC BY-NC-SA 4.0). It gets the first four characters of the SHA-256
of a video, and answers for every video that begins so, so it does not hear
which one you play. With all of it off in Settings it is not asked at all.

Changing a playlist sends what the scripts of youtube.com send (create, delete,
add, remove, move, rename); there is no promise from YouTube that this stays
as it is.

| Playing | |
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
| Ctrl+D | add to a playlist |
| Ctrl+S | save the online video, with Downloads |
| Ctrl+C, Ctrl+A | paused: copy the selected text, select all of it |
| Ctrl+F | search |

| Pictures | |
|-----|---|
| Left, Right | the one before, the next |
| `+`, `-`, wheel | closer, further |
| 0, 1, double click | whole, its own size |
| R | turn |
| F5 | slideshow |
| Delete | to the Trash |
| hold | what is there comes off the picture |
| draw around something | that comes off the picture |
| Ctrl+C | copy: the text that is selected, what came off, or the picture |
| Ctrl+S | save what came off |
| Ctrl+A | all the text in the picture |

| File | What |
|------|------|
| `src/mpv.rs` | libmpv: options, commands, events, drawing |
| `src/video.rs` | the widget with the picture |
| `src/player.rs` | the player: controls, playlist, menus |
| `src/home.rs` | the media centre: Home, Online, Gallery |
| `src/lists.rs` | the page of an album or playlist, adding to playlists |
| `src/playlists.rs` | the playlist files |
| `src/viewer.rs`, `src/image.rs` | looking at pictures, reading them |
| `src/text.rs` | the text in a picture: reading, searching, translating |
| `src/still.rs` | the text in a paused video |
| `src/lens.rs` | translations over that text, and its menu |
| `src/lift.rs` | an object of a picture by itself: cut out, copied, saved, looked up |
| `src/library.rs` | the files in your folders, and their thumbnails |
| `src/account.rs` | the YouTube account: recommendations, subscriptions, playlists |
| `src/youtube.rs` | what YouTube answers: searching, channels, playlists |
| `src/channel.rs` | the page of a channel |
| `src/web.rs` | yt-dlp: the streams, chapters and subtitles of a page |
| `src/sponsor.rs` | SponsorBlock: what to skip |
| `src/history.rs` | what you viewed, and where you stopped |
| `src/save.rs` | saving online videos, with [Downloads](https://github.com/MVDW-SplashOS/SplashDownloads) |
| `src/prefs.rs` | the settings |
| `src/mpris.rs` | media keys and the shell |
| `src/gui.rs` | the window |

## Building

```sh
cargo build --release
```

On Debian: `sudo apt install libgtk-4-dev libadwaita-1-dev libmpv-dev ffmpeg quickjs`,
and a recent [yt-dlp](https://github.com/yt-dlp/yt-dlp/releases) as
`~/.local/share/splash-downloads/yt-dlp` (Debian's is too old for YouTube).

Needs GTK 4.12+, libadwaita 1.5+ and libmpv (mpv 0.37+). On SplashOS that
libadwaita is [SplashAdwaita](https://github.com/MVDW-SplashOS/SplashAdwaita),
which the glass of the controls comes from. It runs `ffmpeg` and
`ffprobe` for thumbnails and tags, `yt-dlp`, `python3` and `curl` for YouTube.

`packaging/` is the SplashBuilder recipe. `.github/workflows/package.yml`
publishes the source tarball with the vendored crates as `v<version>`. For
`configuration/upstream-sources.yml`:

```yaml
splash_media:
  url: "https://github.com/MVDW-SplashOS/SplashMedia/releases/download/v{VERSION}/splash_media-{VERSION}.tar.xz"
  subdir: true
```

## Tests

```sh
cargo test --lib
for t in gui online save hands eyes lift app wrong; do
  env -u WAYLAND_DISPLAY -u DISPLAY GDK_BACKEND=x11 GTK_A11Y=none GSETTINGS_BACKEND=memory \
    dbus-run-session --config-file=tests/bus.conf -- xvfb-run -a cargo test --test $t
done
```

Without unsetting `WAYLAND_DISPLAY` they would open on your own desktop, and
so would the file manager without `tests/bus.conf`.

| Test | What it does |
|---|---|
| `gui` | files of this computer: videos, music, pictures, playlists |
| `online` | YouTube, with and without an account |
| `save` | Ctrl+S, with a Downloads that is made up |
| `hands` | keys, pointer, menus, dialogs and the player, full screen (with `kwin_x11`, when it is there) |
| `eyes` | the picture viewer |
| `lift` | an object that comes off a picture |
| `app` | the program itself, over D-Bus |
| `wrong` | no connection, refusals, damaged files |

They play small files that ffmpeg makes, and ask a YouTube that is made up
(`tests/common`). `SPLASH_SHOTS=<dir>` saves pictures of the window.

## License

GPL-3.0-or-later.
