# Written by scripts/formula.sh; do not edit by hand.
class Axio < Formula
  desc "Minimal, fast coding agent in one Rust binary"
  homepage "https://github.com/axio-sh/axio"
  version "0.14.0"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/axio-sh/axio/releases/download/v0.14.0/axio-aarch64-apple-darwin"
      sha256 "52035e44d25de3ccdf0636c75c83d2a153fdb9c8f939342fbb0e7ca83a9e9c56"
    end
    on_intel do
      url "https://github.com/axio-sh/axio/releases/download/v0.14.0/axio-x86_64-apple-darwin"
      sha256 "b99faba268d9950604b2ef88d76e0a9a7c31c3402f72839c1482a02c175b45c7"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/axio-sh/axio/releases/download/v0.14.0/axio-aarch64-unknown-linux-musl"
      sha256 "8ca7e0e57031e06c0bc0cc21fd860cabfe36b97669fcfabaeed0f7a0b0888b5a"
    end
    on_intel do
      url "https://github.com/axio-sh/axio/releases/download/v0.14.0/axio-x86_64-unknown-linux-musl"
      sha256 "f278c4686d2d397c13b1c6155b309228540431355455bd78325ee2258064ed8f"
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
