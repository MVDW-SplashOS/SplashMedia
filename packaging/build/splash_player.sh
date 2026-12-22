# splash-player - SplashOS Media Player. Needs gtk4, splash_adwaita, mpv
# (libmpv). Crates are vendored in the release tarball: offline build.
# Runtime tools: ffmpeg (pictures of films), yt-dlp and curl (YouTube).
export CARGO_HOME="$PWD/.cargo-home"
cargo build --release --offline

install -v -D -m755 target/release/splash-player /usr/bin/splash-player
install -v -D -m644 data/com.splashos.Player.desktop /usr/share/applications/com.splashos.Player.desktop
install -v -D -m644 data/com.splashos.Player.svg /usr/share/icons/hicolor/scalable/apps/com.splashos.Player.svg
install -v -D -m644 data/settings/com.splashos.Player.json /usr/share/splashos/settings/com.splashos.Player.json

# an older cache would hide the icon
gtk4-update-icon-cache -qtf /usr/share/icons/hicolor
