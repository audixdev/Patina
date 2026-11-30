# `nix-build` / `nix-env -if .`: see nix/package.nix.
{ pkgs ? import <nixpkgs> { } }:
pkgs.callPackage ./nix/package.nix { }
