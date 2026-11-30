# Development shell for Patina on Nix/NixOS.
#   nix-shell            # enter
#   nix-shell --run "cargo build"
{ pkgs ? import <nixpkgs> { } }:
let
  runtimeLibs = with pkgs; [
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
in
pkgs.mkShell {
  packages = with pkgs; [
    cargo
    rustc
    rustfmt
    clippy
    cargo-deny
    rust-analyzer
    pkg-config
    nodejs
    librsvg # rsvg-convert for scripts/package-linux.sh
  ] ++ runtimeLibs;
  # winit/wgpu dlopen these at runtime.
  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath runtimeLibs;
  RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
  # Some hosts export NIX_LDFLAGS/NIX_CFLAGS_* pointing at an FHS /usr
  # (e.g. from /etc/profile). Linking against a newer host glibc there makes
  # binaries that cannot run against this shell's glibc, so drop /usr paths.
  shellHook = ''
    drop_usr() { sed -E 's#(-idirafter|-isystem) /usr[^ ]*##g; s#-[LI]/usr[^ ]*##g'; }
    export NIX_LDFLAGS="$(echo "$NIX_LDFLAGS" | drop_usr)"
    export NIX_CFLAGS_LINK="$(echo "''${NIX_CFLAGS_LINK:-}" | drop_usr)"
    export NIX_CFLAGS_COMPILE="$(echo "$NIX_CFLAGS_COMPILE" | drop_usr)"
  '';
}
