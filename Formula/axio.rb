# Written by scripts/formula.sh; do not edit by hand.
class Axio < Formula
  desc "Minimal, fast coding agent in one Rust binary"
  homepage "https://github.com/umbra-me/axio"
  version "0.9.0"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/umbra-me/axio/releases/download/v0.9.0/axio-aarch64-apple-darwin"
      sha256 "eeb4928d609897165a0f0d4f0c7b9798fe479960d107889e637379ba23254cb9"
    end
    on_intel do
      url "https://github.com/umbra-me/axio/releases/download/v0.9.0/axio-x86_64-apple-darwin"
      sha256 "d1e9bd4a444e3b3a4975c43f575a77fdb7ec7832dcc9b5eb368b3332e86724b9"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/umbra-me/axio/releases/download/v0.9.0/axio-aarch64-unknown-linux-musl"
      sha256 "21f2de77ce275741572a5fb095472d88e73bf34891ce37971d1d31e8bf14a854"
    end
    on_intel do
      url "https://github.com/umbra-me/axio/releases/download/v0.9.0/axio-x86_64-unknown-linux-musl"
      sha256 "7b1842e6834f5de38f36cd8d7559cf71312c9c7b9e28c5fa2f7655059381f87f"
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
