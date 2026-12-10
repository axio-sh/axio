# Written by scripts/formula.sh; do not edit by hand.
class Axio < Formula
  desc "Minimal, fast coding agent in one Rust binary"
  homepage "https://github.com/umbra-me/axio"
  version "0.13.0"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/umbra-me/axio/releases/download/v0.13.0/axio-aarch64-apple-darwin"
      sha256 "7e3a6e859473a5078090b89894e9a08c4e47b3d47f1dcd555ca6df5685562211"
    end
    on_intel do
      url "https://github.com/umbra-me/axio/releases/download/v0.13.0/axio-x86_64-apple-darwin"
      sha256 "6d51d6bc28235d3e5fd2968a68469431fc5b60248c7c93abd2c5799a320df476"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/umbra-me/axio/releases/download/v0.13.0/axio-aarch64-unknown-linux-musl"
      sha256 "5626d18f32ff369ce8b2c04dd9e6002c2b6ab92c23868531ae8dcd3215cf30f0"
    end
    on_intel do
      url "https://github.com/umbra-me/axio/releases/download/v0.13.0/axio-x86_64-unknown-linux-musl"
      sha256 "7109b06990930787f71a19d43f2e6c0eb7e08a407f88d0b23de206bac4500c7a"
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
