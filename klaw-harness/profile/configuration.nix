{ pkgs, ... }:
{
  boot.loader.grub.device = "nodev";
  fileSystems."/" = { device = "/dev/sda1"; fsType = "ext4"; };
  services.openssh.enable = true;
  services.nginx.enable = true;
  services.postgresql.enable = true;
  users.users.alice = { isNormalUser = true; packages = [ pkgs.git pkgs.firefox pkgs.ripgrep ]; };
  system.stateVersion = "26.05";
}
