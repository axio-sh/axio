# Written by scripts/formula.sh; do not edit by hand.
class Axio < Formula
  desc "Minimal, fast coding agent in one Rust binary"
  homepage "https://github.com/umbra-me/axio"
  version "0.8.0"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/umbra-me/axio/releases/download/v0.8.0/axio-aarch64-apple-darwin"
      sha256 "468082a29759fbcc0fe8ce48c0cc9a01105c3a6deb72fc36113d3e1c3564d198"
    end
    on_intel do
      url "https://github.com/umbra-me/axio/releases/download/v0.8.0/axio-x86_64-apple-darwin"
      sha256 "e5b07ecef67aa31551d9591b23f1c5e8bb92bbf20cdf070abf5bd8ba5a039eab"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/umbra-me/axio/releases/download/v0.8.0/axio-aarch64-unknown-linux-musl"
      sha256 "f09ad91bfdac3aa588b9582a6b0bbbd0c8d52929a12bf4ba3654806d0873f4e7"
    end
    on_intel do
      url "https://github.com/umbra-me/axio/releases/download/v0.8.0/axio-x86_64-unknown-linux-musl"
      sha256 "aea8a911c034efbcf672ac6430cdb7214a9f90f17f1a4c7600afbcdb9d23dc37"
    end
  end

  def install
    bin.install Dir["axio-*"].first => "axio"
    %w[ax axio-full axio-min].each { |name| bin.install_symlink "axio" => name }
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/axio --version")
  end
end
