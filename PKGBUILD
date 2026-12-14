pkgname=krono
pkgver=0.1.0
pkgrel=1
pkgdesc="Sleek, square-edge, transparent Wayland launcher inspired by KDE KRunner and Dux Shell"
arch=('x86_64')
license=('MIT')
depends=('gtk4' 'gtk4-layer-shell' 'gdk-pixbuf2' 'sqlite' 'wl-clipboard')
optdepends=(
    'cliphist: clipboard history integration'
    'fd: fast file search'
    'foot: terminal command/SSH runner'
)
makedepends=('cargo')

build() {
    cd "$startdir"
    cargo build --release --locked
}

package() {
    cd "$startdir"
    install -Dm755 "target/release/krono" "$pkgdir/usr/bin/krono"
    install -Dm644 "contrib/krono.service" "$pkgdir/usr/lib/systemd/user/krono.service"
}
