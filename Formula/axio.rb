# Written by scripts/formula.sh; do not edit by hand.
class Axio < Formula
  desc "Minimal, fast coding agent in one Rust binary"
  homepage "https://github.com/umbra-me/axio"
  version "0.10.0"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/umbra-me/axio/releases/download/v0.10.0/axio-aarch64-apple-darwin"
      sha256 "bebbaf0d2d0c71dbcd130cc62a51f150bc4049c4dce1d649842fd2c4914654ca"
    end
    on_intel do
      url "https://github.com/umbra-me/axio/releases/download/v0.10.0/axio-x86_64-apple-darwin"
      sha256 "38f4517dc7233f4fbed65bd59175846b28652a9c652363bc93d61b365249f0f9"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/umbra-me/axio/releases/download/v0.10.0/axio-aarch64-unknown-linux-musl"
      sha256 "041c701ba9c40d9cec5d8e87d9d402389f02ea0744ad62c81cdd420850985912"
    end
    on_intel do
      url "https://github.com/umbra-me/axio/releases/download/v0.10.0/axio-x86_64-unknown-linux-musl"
      sha256 "cac1d01123bdf967f054e1fe9f74e2bfad756f55a8074430c93d8e9048dfdd10"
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
