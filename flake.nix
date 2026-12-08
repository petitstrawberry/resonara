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
  };
  outputs = { nixpkgs, scarlet-rust-toolchain, ... }: let
    systems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
    shell = system: let
    pkgs = import nixpkgs { inherit system; };
    rust = scarlet-rust-toolchain.packages.${system}.scarlet-rust-toolchain;
    runtime = with pkgs; lib.optionals stdenv.isLinux [ alsa-lib fontconfig freetype vulkan-loader mesa libxkbcommon wayland libGL libx11 libxcursor libxi libxrandr libxcb stdenv.cc.cc.lib ];
  in pkgs.mkShell {
      packages = [ rust pkgs.rustfmt pkgs.python3 pkgs.pkg-config pkgs.fontconfig pkgs.dejavu_fonts  ] ++ pkgs.lib.optionals pkgs.stdenv.isLinux [ pkgs.xorg-server pkgs.xauth pkgs.vulkan-tools pkgs.xdotool pkgs.imagemagick pkgs.alsa-utils ] ++ runtime;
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
        fileset = lib.fileset.unions [ ./.cargo ./Cargo.toml ./Cargo.lock ./crates ./plugins ./vendor ];
      };
      # As scripts/verify-scarlet builds and audits it.
      app = scarlet-rust-toolchain.lib.buildRustPackage {
        inherit pkgs src target;
        name = "resonara-${arch}";
        cargoHash = "sha256-kRwAUWHtPVSLgKfRwB6w+gbPfXEV5SmEzzHIHEa6u4A=";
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
        (plugin "resonara-freeverb" "sha256-75KzLTeXOV3biA3S+0nwLFfrPuGuPrC+nkFutRrRf9s=")
      ];
    # Copied rather than linked: an image stages this tree as it is.
    in pkgs.runCommand "resonara-scarlet-${arch}" {} ''
      mkdir -p $out
      ${lib.concatMapStringsSep "\n" (p: "cp -R ${p}/. $out/ && chmod -R u+w $out") ([ app ] ++ plugins)}
    '';
  in {
    devShells = nixpkgs.lib.genAttrs systems (system: { default = shell system; });
    packages = nixpkgs.lib.genAttrs systems (system: {
      scarlet-aarch64 = scarlet system "aarch64";
      scarlet-riscv64 = scarlet system "riscv64";
    });
  };
}
