# Linux test image: Rust + a headless desktop accessibility stack + Firefox.
FROM rust:1-bookworm
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      dbus dbus-x11 at-spi2-core libatk-adaptor xvfb xdotool \
      python3-gi gir1.2-gtk-3.0 tesseract-ocr imagemagick espeak-ng \
      libasound2-dev pkg-config firefox-esr fonts-dejavu-core \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
