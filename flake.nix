{
  description = "orbweave, an agent-first browser with Spaces";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "x86_64-darwin"
        "aarch64-darwin"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
      workspace = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).workspace.package;
      package =
        pkgs:
        let
          inherit (pkgs) lib stdenv;
        in
        pkgs.rustPlatform.buildRustPackage {
          pname = "orbweave";
          version = workspace.version;
          src = lib.fileset.toSource {
            root = ./.;
            fileset = lib.fileset.unions [
              ./Cargo.toml
              ./Cargo.lock
              ./.cargo
              ./crates
              ./packaging/linux
              ./packaging/icons
              ./packaging/macos
              ./site/static/favicon.svg
              ./LICENSE
            ];
          };
          cargoLock.lockFile = ./Cargo.lock;
          cargoBuildFlags = [
            "--package"
            "orbweave"
          ];
          doCheck = false;
          nativeBuildInputs = lib.optionals stdenv.hostPlatform.isLinux [
            pkgs.pkg-config
            pkgs.wrapGAppsHook4
          ];
          buildInputs = lib.optionals stdenv.hostPlatform.isLinux [
            pkgs.glib
            pkgs.glib-networking
            pkgs.gtk4
            pkgs.webkitgtk_6_0
            pkgs.gst_all_1.gst-plugins-base
            pkgs.gst_all_1.gst-plugins-good
            pkgs.gst_all_1.gst-plugins-bad
            pkgs.gst_all_1.gst-libav
          ];
          postInstall =
            if stdenv.hostPlatform.isDarwin then
              ''
                app=$out/Applications/Orbweave.app/Contents
                mkdir -p $app/MacOS $app/Resources
                sed -e "s/@VERSION@/${workspace.version}/g" -e "s/@BUILD@/0/g" packaging/macos/Info.plist > $app/Info.plist
                cp packaging/macos/AppIcon.icns $app/Resources/AppIcon.icns
                ln -s $out/bin/orbweave $app/MacOS/orbweave
              ''
            else
              ''
                install -Dm644 packaging/linux/page.pulkit.orbweave.desktop $out/share/applications/page.pulkit.orbweave.desktop
                sed -e "s/@VERSION@/${workspace.version}/g" -e "s/@DATE@/1970-01-01/g" packaging/linux/page.pulkit.orbweave.metainfo.xml > metainfo.xml
                install -Dm644 metainfo.xml $out/share/metainfo/page.pulkit.orbweave.metainfo.xml
                for size in 16 32 48 64 128 256 512; do
                  install -Dm644 packaging/icons/$size.png $out/share/icons/hicolor/''${size}x''${size}/apps/page.pulkit.orbweave.png
                done
                install -Dm644 site/static/favicon.svg $out/share/icons/hicolor/scalable/apps/page.pulkit.orbweave.svg
              '';
          meta = {
            description = "Agent-first browser with Spaces";
            homepage = "https://orbweave.pulkit.page";
            license = pkgs.lib.licenses.mit;
            mainProgram = "orbweave";
            platforms = systems;
          };
        };
    in
    {
      packages = forAllSystems (pkgs: rec {
        orbweave = package pkgs;
        default = orbweave;
      });

      apps = forAllSystems (pkgs: {
        default = {
          type = "app";
          program = "${self.packages.${pkgs.stdenv.hostPlatform.system}.default}/bin/orbweave";
          meta.description = "Run orbweave";
        };
      });

      checks = forAllSystems (pkgs: {
        orbweave = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      });

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          inputsFrom = [ self.packages.${pkgs.stdenv.hostPlatform.system}.default ];
          packages = [
            pkgs.cargo
            pkgs.rustc
            pkgs.clippy
            pkgs.rustfmt
            pkgs.nodejs
          ];
        };
      });
    };
}
