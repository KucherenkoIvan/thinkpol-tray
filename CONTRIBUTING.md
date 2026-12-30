# Contributing

This is a personal project, kept up in spare time. Small fixes are welcome as they are. Before a big change, open an issue and say what you plan: it may not fit, and an answer may take a while.

## Build and test

You need Git, `make`, [Rust](https://rustup.rs) 1.101 or later with `rustfmt` and `clippy`, and `protoc`. The commands build the app of the system they run on. For Linux use the image, and for Windows see [Building](docs/building.md).

```sh
make test
make lint
```

Try a change against the stand-in, as the [front page](README.md#try-it) shows. It changes nothing on your computer.

There is no CI. Run the tests and the linter yourself before you open a pull request.

## What a change needs

- A test that fails without it, where a test can see it. A change of the looks needs pictures, light and dark.
- The docs that it makes wrong, corrected in the same change.
- As little code as does the job. A new crate needs a reason.
- The same behaviour on macOS, Windows and Linux, or a word on why not. Say which of them you tried it on.
- `proto/localapi.proto` is a copy from [thinkpol-vpn](https://github.com/KucherenkoIvan/thinkpol-vpn). Change it there.

## Commits

[Conventional commits](https://www.conventionalcommits.org) in English: `fix: keep the kill switch on while a map changes`. Name a branch after what it does. One change for each pull request.

Nothing private goes into code, tests, docs or commit messages: no keys, no join links, no names or addresses of real people, servers and networks. Use `192.0.2.1`, `2001:db8::1` and `example.net`.

What you send is under the repository's [licence](LICENSE).
