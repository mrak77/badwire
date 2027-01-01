# Maintainer: mrak77 <pb.mrak@yandex.ru>
pkgname=badwire
pkgver=1.3.2
pkgrel=1
pkgdesc="BadWire is a simple GUI for simulating network problems with tc-netem"
arch=('x86_64')
url="https://github.com/mrak77/badwire"
license=('GPL-3.0-or-later')
options=(!debug)
depends=('gtk3' 'iproute2' 'kmod' 'polkit' 'curl')
makedepends=('cargo')
source=("$pkgname-$pkgver.tar.gz::https://github.com/mrak77/badwire/archive/refs/tags/v$pkgver.tar.gz")
sha256sums=('61e37b00addee6c4dbff9ef350a1613cda8b4afde7cea256337be8b037b316f9')

build() {
    cd "$srcdir/$pkgname-$pkgver"
    cargo build --release --locked
}

package() {
    cd "$srcdir/$pkgname-$pkgver"
    if [ -f "target/release/badwire" ]; then
        _bin="target/release/badwire"
    else
        _bin="target/release/BadWire"
    fi
    install -Dm755 "$_bin" "$pkgdir/usr/bin/badwire"

    for size in 16 22 32 48 64 256; do
        install -Dm644 "assets/icons/${size}x${size}/badwire.png" "$pkgdir/usr/share/icons/hicolor/${size}x${size}/apps/badwire.png"
    done

    install -Dm644 "packaging/badwire.desktop" "$pkgdir/usr/share/applications/badwire.desktop"
    install -Dm755 "packaging/helper/badwire-tc-helper" "$pkgdir/usr/lib/badwire/badwire-tc-helper"
    install -Dm644 "packaging/polkit/badwire.policy" "$pkgdir/usr/share/polkit-1/actions/org.mrak77.badwire.run-tc.policy"

    # Локали: en/ru встроены в бинарник, но каталог нужен для доп. локалей
    # и переопределения встроенных (см. locales_dir() в src/i18n.rs).
    for f in locales/*.json; do
        [ -f "$f" ] || continue
        install -Dm644 "$f" "$pkgdir/usr/share/badwire/locales/$(basename "$f")"
    done
}
