{
  description = "Resonara native DAW";
  nixConfig = {
    extra-substituters = [ "https://scarlet-rust-toolchain.cachix.org" ];
    extra-trusted-public-keys = [ "scarlet-rust-toolchain.cachix.org-1:p+coBExi0nNTIvWF/oM9H9/1/GhwFtqGZ2Vs+4pYl6o=" ];
  };
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/3e41b24abd260e8f71dbe2f5737d24122f972158";
    # The Scarlet toolchain and its Cargo builder.
    scarlet-rust-toolchain.url = "github:petitstrawberry/scarlet-rust-nix/4fc8f51c28700bcdf99d3e6a9df8efe7345ccef7";
    # The application packager (macOS .app, Linux prefix).
    appcoat = {
      url = "github:petitstrawberry/appcoat/3ddff8882449d82ce4c8829d538b0157b5ff0096";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };
  outputs = { nixpkgs, scarlet-rust-toolchain, appcoat, ... }: let
    systems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
    runtimeLibraries = pkgs: with pkgs; lib.optionals stdenv.isLinux [ alsa-lib fontconfig freetype vulkan-loader mesa libxkbcommon wayland libGL libx11 libxcursor libxi libxrandr libxcb stdenv.cc.cc.lib ];
    shell = system: let
    pkgs = import nixpkgs { inherit system; };
    rust = scarlet-rust-toolchain.packages.${system}.scarlet-rust-toolchain;
    runtime = runtimeLibraries pkgs;
  in pkgs.mkShell {
      packages = [ rust appcoat.packages.${system}.appcoat pkgs.rustfmt pkgs.python3 pkgs.pkg-config pkgs.fontconfig pkgs.dejavu_fonts  ] ++ pkgs.lib.optionals pkgs.stdenv.isLinux [ pkgs.xorg-server pkgs.xauth pkgs.vulkan-tools pkgs.xdotool pkgs.imagemagick pkgs.alsa-utils ] ++ runtime;
      LD_LIBRARY_PATH = "${pkgs.lib.makeLibraryPath runtime}";
      FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };


      CARGO_NET_GIT_FETCH_WITH_CLI = "true";
      CARGO_BUILD_JOBS = "4";
      CARGO_PROFILE_DEV_DEBUG = "0";
      CARGO_PROFILE_TEST_DEBUG = "0";
      SSL_CERT_FILE = "${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt";
      GIT_SSL_CAINFO = "${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt";
      shellHook = ''
        export PATH="${rust}/bin:${pkgs.rustfmt}/bin:$PATH"
        # Honor a host-provided certificate bundle (for example on managed networks).
        # TLS verification stays enabled for Nix, Cargo, and Git.
        export SSL_CERT_FILE="''${NIX_SSL_CERT_FILE:-$SSL_CERT_FILE}"
        export GIT_SSL_CAINFO="$SSL_CERT_FILE"
        export TMPDIR=/tmp/resonara-dev
        mkdir -p "$TMPDIR"
        export XDG_RUNTIME_DIR=/tmp/resonara-runtime
        mkdir -p "$XDG_RUNTIME_DIR"
        chmod 700 "$XDG_RUNTIME_DIR"
      '';
    };

    # The desktop application packaged with Appcoat, as scripts/package.py
    # packages it: Resonara.app on macOS, an install prefix on Linux. Both
    # carry the bundled Freeverb as the `plugins` resource.
    package = system: let
      pkgs = import nixpkgs { inherit system; };
      lib = pkgs.lib;
      rust = scarlet-rust-toolchain.packages.${system}.scarlet-rust-toolchain;
      upstreamAppcoat = appcoat.packages.${system}.appcoat;
      packager = if pkgs.stdenv.isDarwin then upstreamAppcoat.overrideAttrs (old: {
        postPatch = (old.postPatch or "") + ''
          substituteInPlace crates/appcoat_build/src/macos.rs \
            --replace-fail /usr/bin/otool ${pkgs.darwin.cctools}/bin/otool \
            --replace-fail /usr/bin/install_name_tool ${pkgs.darwin.cctools}/bin/install_name_tool
          # Defer signing to rcodesign below; Apple's host codesign is not
          # available in the Nix sandbox. Keep Appcoat's dylib relocation.
          ${pkgs.python3}/bin/python3 ${pkgs.writeText "appcoat-nix-signing.py" ''
            from pathlib import Path
            path = Path("crates/appcoat_build/src/macos.rs")
            source = path.read_text()
            start = source.index("    // Changes to load commands invalidate existing signatures.")
            end = source.index("    Ok(())", start)
            path.write_text(source[:start] + source[end:])
          ''}
        '';
      }) else upstreamAppcoat;
      manifest = builtins.fromTOML (builtins.readFile ./crates/resonara-app/Cargo.toml);
      app = (builtins.fromTOML (builtins.readFile ./appcoat.toml)).app;
      src = lib.fileset.toSource {
        root = ./.;
        fileset = lib.fileset.unions [ ./.cargo ./Cargo.toml ./Cargo.lock ./crates ./plugins ./vendor ./appcoat.toml ./assets ];
      };
      # build.rs builds the bundled Freeverb from its own lock with a nested
      # Cargo, so one offline source replacement covers both locks.
      lock = pkgs.runCommand "resonara-host-lock" { nativeBuildInputs = [ pkgs.python3 ]; } ''
        mkdir $out
        python3 ${./scripts/merge-cargo-locks.py} ${src}/Cargo.lock ${src}/plugins/resonara-freeverb/Cargo.lock > $out/Cargo.lock
      '';
      vendor = pkgs.rustPlatform.fetchCargoVendor {
        name = "resonara-host";
        src = lock;
        hash = "sha256-NMJUKTEMcKnHjtuXf+gRHTQgIbOYO64IpdjISA8SlDY=";
      };
      # The build tree as Cargo leaves it: bin/resonara with bin/plugins/.
      binary = pkgs.stdenv.mkDerivation {
        pname = "resonara-unwrapped";
        version = manifest.package.version;
        inherit src;
        nativeBuildInputs = [ rust pkgs.pkg-config ]
          # build.rs relinks Freeverb to the OS libiconv and ad-hoc signs it.
          ++ lib.optionals pkgs.stdenv.isDarwin [ pkgs.darwin.cctools pkgs.darwin.sigtool ];
        buildInputs = runtimeLibraries pkgs;
        buildPhase = ''
          runHook preBuild
          export CARGO_HOME=$TMPDIR/cargo-home
          mkdir -p $CARGO_HOME
          substitute ${vendor}/.cargo/config.toml $CARGO_HOME/config.toml --subst-var-by vendor ${vendor}
          export CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=$TMPDIR/target
          cargo build --offline --locked --release --package resonara --bin resonara
          runHook postBuild
        '';
        installPhase = ''
          runHook preInstall
          install -Dm755 $CARGO_TARGET_DIR/release/resonara $out/bin/resonara
          mkdir -p $out/bin/plugins
          cp $CARGO_TARGET_DIR/release/plugins/resonara-freeverb.clap \
            $CARGO_TARGET_DIR/release/plugins/resonara-freeverb.LICENSE.txt $out/bin/plugins/
          runHook postInstall
        '';
        # Stripping would invalidate Freeverb's signature.
        dontStrip = true;
      };
      platform = if pkgs.stdenv.isDarwin then "macos" else "linux";
      bundleName = if pkgs.stdenv.isDarwin then "${app.name}.app" else app.slug;
      bundle = "$TMPDIR/" + lib.escapeShellArg bundleName;
      fontConfig = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
    in pkgs.runCommand "resonara-${manifest.package.version}" {
      nativeBuildInputs = [ packager ]
        ++ lib.optionals pkgs.stdenv.isDarwin [ pkgs.rcodesign ]
        ++ lib.optionals pkgs.stdenv.isLinux [ pkgs.makeWrapper ];
      meta = {
        description = "Resonara native DAW";
        platforms = systems;
        mainProgram = "resonara";
      };
    } (''
      # appcoat.toml takes the plug-ins from build/appcoat/plugins.
      cp -R ${src} root
      chmod -R u+w root
      mkdir -p root/build/appcoat
      cp -R ${binary}/bin/plugins root/build/appcoat/plugins
      # Writable, so that rcodesign can sign Freeverb inside the bundle.
      chmod -R u+w root/build
      appcoat package --manifest root/appcoat.toml \
        --platform ${platform} --artifact ${binary}/bin/resonara --output ${bundle}
      mkdir -p $out/bin
    '' + lib.optionalString pkgs.stdenv.isDarwin ''
      rcodesign -C /dev/null sign ${bundle}
      mkdir -p $out/Applications
      cp -R ${bundle} $out/Applications/
      ln -s ../Applications/${lib.escapeShellArg "${app.name}.app/Contents/MacOS/${app.executable}"} $out/bin/resonara
    '' + lib.optionalString pkgs.stdenv.isLinux ''
      cp -R ${bundle}/. $out/
      wrapProgram $out/bin/resonara \
        --prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath (runtimeLibraries pkgs)} \
        --set-default FONTCONFIG_FILE ${fontConfig}
    '');

    # Scarlet artifacts, for Scarlet images to compose:
    #
    #   scarlet-<arch>  what platforms/scarlet/bundle.toml stages: bin/resonara
    #                   and the standard CLAP effects under usr/lib/clap
    scarlet = system: arch: let
      pkgs = import nixpkgs { inherit system; };
      lib = pkgs.lib;
      rust = scarlet-rust-toolchain.packages.${system}.scarlet-rust-toolchain;
      target = { aarch64 = "aarch64-unknown-scarlet"; riscv64 = "riscv64gc-unknown-scarlet"; }.${arch};
      src = lib.fileset.toSource {
        root = ./.;
        # build.rs checks the version in appcoat.toml.
        fileset = lib.fileset.unions [ ./.cargo ./Cargo.toml ./Cargo.lock ./crates ./plugins ./vendor ./appcoat.toml ];
      };
      # As scripts/verify-scarlet builds and audits it.
      app = scarlet-rust-toolchain.lib.buildRustPackage {
        inherit pkgs src target;
        name = "resonara-${arch}";
        cargoHash = "sha256-x3TBkymGyYNMaEDVWokKPkSN1D+aFKCCvshGIppWUls=";
        package = "resonara";
        bins = [ "resonara" ];
        postInstall = ''
          python3 ${src}/crates/resonara-clap/scripts/audit-scarlet-host.py $out/bin/resonara --arch ${arch}
        '';
      };
      # Each plugin's build.py, as scripts/scarlet-plugins.py runs it, offline
      # against its own lock's vendored sources.
      plugin = name: hash: let
        vendor = scarlet-rust-toolchain.lib.vendorCargoDeps {
          inherit pkgs hash;
          name = "${name}-${arch}";
          lockFile = "${src}/plugins/${name}/Cargo.lock";
        };
      in pkgs.runCommandCC "${name}-${arch}" {
        nativeBuildInputs = [ rust pkgs.python3 pkgs.llvmPackages_21.bintools-unwrapped ];
      } ''
        cp -R ${src} root
        chmod -R u+w root
        cd root
        export CARGO_HOME=$TMPDIR/cargo-home
        mkdir -p $CARGO_HOME
        cp ${vendor}/.cargo/config.toml $CARGO_HOME/config.toml
        python3 plugins/${name}/build.py --arch ${arch} --toolchain ${rust} --output $TMPDIR/build --offline
        mkdir -p $out/usr/lib/clap
        cp $TMPDIR/build/staging/usr/lib/clap/${name}.clap $TMPDIR/build/staging/usr/lib/clap/${name}.LICENSE.txt $out/usr/lib/clap/
      '';
      plugins = [
        (plugin "resonara-gain" "sha256-AmIexC2WBU/5NSbq63zfYACtA3fhP8CnEIJGdnWDVFw=")
        (plugin "resonara-freeverb" "sha256-5jXjr6qAR4Qxh6/Jy/YmLnYCxESxrOYTWP+YIr7CAUs=")
      ];
    # Copied rather than linked: an image stages this tree as it is.
    in pkgs.runCommand "resonara-scarlet-${arch}" {} ''
      mkdir -p $out
      ${lib.concatMapStringsSep "\n" (p: "cp -R ${p}/. $out/ && chmod -R u+w $out") ([ app ] ++ plugins)}
    '';
  in {
    devShells = nixpkgs.lib.genAttrs systems (system: { default = shell system; });
    packages = nixpkgs.lib.genAttrs systems (system: let resonara = package system; in {
      default = resonara;
      inherit resonara;
      scarlet-aarch64 = scarlet system "aarch64";
      scarlet-riscv64 = scarlet system "riscv64";
    });
  };
}
