# Weather

The SplashOS weather app, written in Rust with GTK 4 and libadwaita, with
the overview of GNOME Weather: now, the coming 24 hours and the coming week
for the places you add. The code is new.

Forecasts and the place search come from [Open-Meteo](https://open-meteo.com/)
(CC BY 4.0), which needs no account or key. Requests go through `curl`. They
contain the coordinates of your places, rounded to about a kilometre, and
nothing else about you; there is no automatic location. Open-Meteo's free
service is for non-commercial use: whoever ships this commercially needs
their own plan or server.

The last forecast is kept, so the app opens with it at once and also works
without a connection.

| File | What |
|------|------|
| `src/model.rs` | the answers of the service and what they mean |
| `src/net.rs` | requests through curl |
| `src/gui.rs` | the window |

`cargo test --lib -- --ignored` also asks the real service.

## Building

```sh
cargo build --release
```

Needs GTK 4.12+ and libadwaita 1.5+. On SplashOS that libadwaita is
[SplashAdwaita](https://github.com/MVDW-SplashOS/SplashAdwaita), a drop-in
replacement: the app gets the SplashOS look from it without any code of its
own. To see that look on another distribution, build against SplashShell's
`.devdeps` (see its README).

`packaging/` is the SplashBuilder recipe. `.github/workflows/package.yml`
publishes the source tarball with the vendored crates as
`v<version>`. For `configuration/upstream-sources.yml`:

```yaml
splash_weather:
  url: "https://github.com/MVDW-SplashOS/SplashWeather/releases/download/v{VERSION}/splash_weather-{VERSION}.tar.xz"
  subdir: true
```

## Tests

```sh
cargo test --lib
env -u WAYLAND_DISPLAY GDK_BACKEND=x11 xvfb-run -a cargo test --test gui
```

The GUI test opens the real window; without unsetting `WAYLAND_DISPLAY` it
would open on your own desktop. `SPLASH_SHOTS=<dir>` saves pictures of it.

## License

GPL-3.0-or-later.
