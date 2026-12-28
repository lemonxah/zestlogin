prefix := env("PREFIX", "/usr")
destdir := env("DESTDIR", "")
root := quote(destdir + prefix)

[doc("Check the format and the lints")]
check:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --locked -- -D warnings

[doc("Run the tests without a virtual machine")]
test:
    cargo test --workspace --locked --no-fail-fast

[doc("Log in, restart and break the login screen in virtual machines")]
test-vm *parts: build
    python3 tests/vm/run.py {{ parts }}

[doc("Build the release binary")]
build:
    cargo build --workspace --release --locked

[doc("Build the Arch packages and install them with pacman. Does not change the login manager")]
install: package
    cd target/package && sudo pacman -U $(makepkg --packagelist)

[doc("Remove the installed Arch packages")]
uninstall:
    @if systemctl is-enabled --quiet zestlogin; then echo "zestlogin is the login manager. Disable it and enable another one first"; exit 1; fi
    sudo pacman -R zestlogin zestsecrets

[doc("Copy the built files without a package, for other distributions")]
install-files:
    pkg/stage.sh {{ root }}
    pkg/stage-zestsecrets.sh {{ root }}
    @if test -z {{ quote(destdir) }}; then systemd-sysusers zestlogin.conf; systemd-tmpfiles --create zestlogin.conf; pkg/selinux.sh install; systemctl daemon-reload; fi

[doc("Remove the files of install-files")]
uninstall-files:
    pkg/unstage.sh {{ root }}
    @if test -z {{ quote(destdir) }}; then pkg/selinux.sh remove; fi

[doc("Build the Arch package from the files in this folder into target/package")]
package:
    pkg/arch/build-local.sh

[doc("Build the packages for the other distributions in containers: target/packages")]
packages:
    pkg/build-all.sh

[doc("Choose the version of zestwall-engine from zestshell: just engine [REV | --local]")]
engine *args:
    @pkg/set-engine.sh {{ args }}

[doc("Test and release a version. GitHub builds the packages: just release [--alpha | --beta] [VERSION] [--dry-run]")]
release *args:
    @pkg/release.sh {{ args }}

[doc("Upload the released version to the Ubuntu PPA: just ppa [--rev N] [--no-upload] [--dry-run]")]
ppa *args:
    @pkg/deb/release-ppa.sh {{ args }}

[doc("Push the released version to the AUR. just release does it for stable versions once the package is there: just aur [--build] [--no-push]")]
aur *args:
    @pkg/arch/release-aur.sh {{ args }}
