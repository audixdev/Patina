# Patina as a Nix package (NixOS and Nix on other distros), with the
# desktop launcher and icons.
#   nix-build                 # ./result/bin/patina
#   nix-env -if .             # install into your profile (launcher shows up
#                             # in the application menu)
#   nix-env -e patina         # remove it again
# Release archives for other distributions come from
# .github/workflows/release.yml.
{
  lib,
  rustPlatform,
  pkg-config,
  makeWrapper,
  librsvg,
  wayland,
  libxkbcommon,
  vulkan-loader,
  libGL,
  libx11,
  libxcb,
  libxcursor,
  libxi,
  libxrandr,
  fontconfig,
  freetype,
}:
let
  # winit/wgpu dlopen these at runtime (same list as shell.nix).
  runtimeLibs = [
    wayland
    libxkbcommon
    vulkan-loader
    libGL
    libx11
    libxcb
    libxcursor
    libxi
    libxrandr
    fontconfig
    freetype
  ];
  src = lib.cleanSourceWith {
    src = lib.cleanSource ../.;
    filter =
      path: _type:
      let
        rel = lib.removePrefix (toString ../. + "/") (toString path);
      in
      !(lib.hasPrefix "target" rel || lib.hasPrefix "result" rel);
  };
in
rustPlatform.buildRustPackage {
  pname = "patina";
  version = (lib.importTOML ../Cargo.toml).workspace.package.version;
  inherit src;
  cargoLock.lockFile = ../Cargo.lock;

  cargoBuildFlags = [
    "-p"
    "patina-app"
  ];
  # The workspace tests need a display, a shell and language servers; CI
  # runs them.
  doCheck = false;

  nativeBuildInputs = [
    pkg-config
    makeWrapper
    librsvg
  ];
  buildInputs = runtimeLibs;

  postInstall = ''
    wrapProgram $out/bin/patina \
      --prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath runtimeLibs}

    install -Dm644 assets/linux/patina.desktop $out/share/applications/patina.desktop
    install -Dm644 assets/brand/icon.svg $out/share/icons/hicolor/scalable/apps/patina.svg
    for size in 16 24 32 48 64 128 256 512; do
      src=assets/brand/icon.svg
      [ "$size" -lt 48 ] && src=assets/brand/icon-small.svg
      mkdir -p $out/share/icons/hicolor/''${size}x''${size}/apps
      rsvg-convert -w $size -h $size $src -o $out/share/icons/hicolor/''${size}x''${size}/apps/patina.png
    done
  '';

  meta = {
    description = "Fast, lightweight native code editor that runs VS Code extensions";
    homepage = "https://github.com/audixdev/Patina";
    license = with lib.licenses; [
      mit
      asl20
    ];
    mainProgram = "patina";
    platforms = lib.platforms.linux;
  };
}
