let
  nixpkgs = builtins.fetchTree (builtins.fromJSON (builtins.readFile ../flake.lock)).nodes.nixpkgs.locked;
  pkgs = import nixpkgs.outPath { system = "x86_64-linux"; };
  inherit (pkgs) lib;
  sets = (import ../packaging/scopes.nix { inherit lib; officialRelease = false; src = { outPath = ../.; }; }).packageSetsFor { inherit pkgs; };
  devFlake.getSystem = _: { pre-commit.settings = { rawConfig = { }; package = pkgs.hello; installationScript = ""; }; };
  base = import ../packaging/dev-shell.nix { inherit lib devFlake; } { inherit pkgs; nixComponents = sets.nixComponents; };
in
(base.small).overrideAttrs (old: {
  nativeBuildInputs = old.nativeBuildInputs ++ [ pkgs.perf pkgs.cargo pkgs.rustc pkgs.cxx-rs pkgs.clang-tools ];
  passthru = old.passthru // { inherit nixpkgs; };
})
