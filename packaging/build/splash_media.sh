# splash-media - SplashOS Media. Needs gtk4, splash_adwaita, mpv
# (libmpv). Crates are vendored in the release tarball: offline build.
# Runtime tools: ffmpeg (thumbnails, tags, pictures), yt-dlp and curl (YouTube).
export CARGO_HOME="$PWD/.cargo-home"
cargo build --release --offline

install -v -D -m755 target/release/splash-media /usr/bin/splash-media
install -v -D -m644 data/com.splashos.Media.desktop /usr/share/applications/com.splashos.Media.desktop
install -v -D -m644 data/com.splashos.Media.svg /usr/share/icons/hicolor/scalable/apps/com.splashos.Media.svg
install -v -D -m644 data/settings/com.splashos.Media.json /usr/share/splashos/settings/com.splashos.Media.json

# an older cache would hide the icon
gtk4-update-icon-cache -qtf /usr/share/icons/hicolor
