# What the app for Linux is built and drawn in: the oldest Ubuntu that it runs on,
# so that it needs nothing newer.
#   docker build --target build -t thinkpol-tray-build linux
ARG UBUNTU=24.04
FROM --platform=linux/amd64 ubuntu:$UBUNTU AS build
RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates curl gcc libadwaita-1-dev libc6-dev libprotobuf-dev pkg-config protobuf-compiler \
    && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_HOME=/opt/rust CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --component clippy,rustfmt \
    && chmod -R a+rwX /opt/cargo

# Ubuntu's own desktop on a screen that isn't there, for linux/pictures.py.
FROM --platform=linux/amd64 ubuntu:$UBUNTU AS desktop
RUN apt-get update && apt-get install -y --no-install-recommends \
        adwaita-icon-theme dbus-user-session dconf-cli fonts-ubuntu gir1.2-gtk-4.0 gnome-shell gnome-shell-extension-appindicator \
        gsettings-ubuntu-schemas libadwaita-1-0 libgl1-mesa-dri librsvg2-common python3-gi \
        ubuntu-session ubuntu-settings ubuntu-wallpapers xdg-desktop-portal-gnome yaru-theme-gnome-shell yaru-theme-gtk yaru-theme-icon \
    && rm -rf /var/lib/apt/lists/*
RUN useradd -m member
USER member
