pkgname=krono
pkgver=0.1.10
pkgrel=1
pkgdesc="Sleek, square-edge, transparent Wayland launcher inspired by KDE KRunner and Dux Shell"
arch=('x86_64')
license=('MIT')
depends=('gtk4' 'gtk4-layer-shell' 'sqlite' 'wl-clipboard')
optdepends=(
    'cliphist: clipboard history integration'
    'fd: fast file search'
    'foot: terminal command/SSH runner'
    'fftabs: Firefox open tab search and switching'
)
makedepends=('cargo')

build() {
    cd "$startdir"
    cargo build --release --locked --offline
}

package() {
    cd "$startdir"
    install -Dm755 "target/release/krono" "$pkgdir/usr/bin/krono"
    install -Dm755 "target/release/krono-ctl" "$pkgdir/usr/bin/krono-ctl"
    install -Dm644 "contrib/krono.service" "$pkgdir/usr/lib/systemd/user/krono.service"
    install -Dm644 "README.md" "$pkgdir/usr/share/doc/krono/README.md"
    install -Dm644 "docs/DESIGN.md" "$pkgdir/usr/share/doc/krono/DESIGN.md"
    install -Dm644 "contrib/config.toml.example" "$pkgdir/usr/share/doc/krono/config.toml.example"
    install -Dm644 "contrib/commands.toml.example" "$pkgdir/usr/share/doc/krono/commands.toml.example"
    install -Dm644 "LICENSE" "$pkgdir/usr/share/licenses/krono/LICENSE"
}
