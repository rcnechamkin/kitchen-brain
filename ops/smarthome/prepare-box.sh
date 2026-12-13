#!/bin/sh
# One-time setup of the smart-home box (EliteDesk 800 G3 Mini, Ubuntu Server 24.04).
# Run on the box itself:   sudo sh prepare-box.sh [hostname]
# Installs Docker Engine + compose from Docker's apt repo, rotates container logs,
# sets the time zone, turns on security updates and makes ~/smart-home.
# Safe to run again. Then follow docs/smart-home-box-migration.md.
set -eu

main() {
  [ "$(id -u)" -eq 0 ] || { echo "Run it with sudo." >&2; exit 1; }
  user="${SUDO_USER:-cody}"
  . /etc/os-release
  [ "$ID" = ubuntu ] || echo "Warning: written for Ubuntu 24.04; this is $PRETTY_NAME." >&2

  if [ -n "${1:-}" ]; then
    hostnamectl set-hostname "$1"
  fi
  timedatectl set-timezone America/Los_Angeles

  apt-get update -q
  apt-get install -yq ca-certificates curl rsync unattended-upgrades

  # Docker's own packages: Ubuntu's docker.io lags behind.
  if ! command -v docker >/dev/null 2>&1; then
    install -m 0755 -d /etc/apt/keyrings
    curl -fsSL https://download.docker.com/linux/ubuntu/gpg -o /etc/apt/keyrings/docker.asc
    chmod a+r /etc/apt/keyrings/docker.asc
    echo "deb [arch=$(dpkg --print-architecture) signed-by=/etc/apt/keyrings/docker.asc] https://download.docker.com/linux/ubuntu $VERSION_CODENAME stable" \
      > /etc/apt/sources.list.d/docker.list
    apt-get update -q
    apt-get install -yq docker-ce docker-ce-cli containerd.io docker-buildx-plugin docker-compose-plugin
  fi

  # Container logs rotate, so they never fill the SSD. Docker's data stays on
  # the internal SSD (the default /var/lib/docker): that is the point of this box.
  if [ ! -f /etc/docker/daemon.json ]; then
    mkdir -p /etc/docker
    printf '{\n  "log-driver": "json-file",\n  "log-opts": { "max-size": "20m", "max-file": "3" }\n}\n' > /etc/docker/daemon.json
  fi
  systemctl enable docker >/dev/null 2>&1
  systemctl restart docker
  usermod -aG docker "$user"

  # Security updates install themselves.
  printf 'APT::Periodic::Update-Package-Lists "1";\nAPT::Periodic::Unattended-Upgrade "1";\n' > /etc/apt/apt.conf.d/20auto-upgrades

  sudo -u "$user" mkdir -p "/home/$user/smart-home"
  docker run --rm hello-world >/dev/null && echo "Docker works."

  echo
  echo "Done. Still to do by hand:"
  echo "  - Log out and back in, so $user can run docker without sudo."
  echo "  - Router: reserve this box's address ($(hostname -I | cut -d' ' -f1))."
  echo "  - BIOS (F10 at boot > Advanced > Power-On Options): After Power Loss = Power On,"
  echo "    so the box comes back by itself after a power cut."
  echo "  - SSH: add Avrana's key (~/.ssh/id_ed25519.pub on Avrana) to ~/.ssh/authorized_keys here."
}

main "$@"
