#!/bin/bash
# 인텔과 Apple 칩에서 모두 도는 OCM.app과 dist/OCM-<버전>-mac.dmg를 만든다. macOS에서 실행한다.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
export MACOSX_DEPLOYMENT_TARGET=13.0
# 실행 파일에 빌드한 사람의 폴더 경로가 남지 않게 한다.
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo"$'\x1f'"--remap-path-prefix=$PWD=ocm"

targets=(aarch64-apple-darwin x86_64-apple-darwin)
rustup target add "${targets[@]}"
for target in "${targets[@]}"; do
  cargo build --release --locked --target "$target" --bin ocm --bin ocm-cli
done

work=target/mac
rm -rf "$work"
app="$work/disk/OCM.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$work/OCM.iconset" dist
for pair in ocm:OCM ocm-cli:ocm-cli; do
  lipo -create -output "$app/Contents/MacOS/${pair#*:}" \
    "target/${targets[0]}/release/${pair%:*}" "target/${targets[1]}/release/${pair%:*}"
done

cargo run --release --locked --example icon -- 1024 "$work/icon.png"
for size in 16 32 128 256 512; do
  sips -z $size $size "$work/icon.png" --out "$work/OCM.iconset/icon_${size}x${size}.png" >/dev/null
  sips -z $((size * 2)) $((size * 2)) "$work/icon.png" --out "$work/OCM.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$work/OCM.iconset" -o "$app/Contents/Resources/OCM.icns"
cp LICENSE "$app/Contents/Resources/LICENSE.txt"
cp assets/fonts/OFL.txt "$app/Contents/Resources/Pretendard-OFL.txt"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>OCM</string>
  <key>CFBundleDisplayName</key><string>OCM</string>
  <key>CFBundleIdentifier</key><string>io.github.mariglilly-source.ocm</string>
  <key>CFBundleExecutable</key><string>OCM</string>
  <key>CFBundleIconFile</key><string>OCM</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleLocalizations</key><array><string>en</string><string>ko</string></array>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSHumanReadableCopyright</key><string>© 2026 STUDIO MUEIL</string>
</dict></plist>
PLIST
plutil -lint "$app/Contents/Info.plist"

# 개발자 인증서가 없을 때의 임시 서명. Apple 칩은 서명이 없는 프로그램을 실행하지 않는다.
codesign --force --sign "${OCM_SIGN:--}" "$app/Contents/MacOS/ocm-cli"
codesign --force --sign "${OCM_SIGN:--}" "$app"
codesign --verify --deep --strict "$app"

ln -s /Applications "$work/disk/Applications"
dmg="dist/OCM-$version-mac.dmg"
rm -f "$dmg"
hdiutil create -quiet -volname "OCM $version" -srcfolder "$work/disk" -format UDZO "$dmg"
lipo -archs "$app/Contents/MacOS/OCM"
ls -l "$dmg"
