# Perfil de mkimage para la ISO live de MakiOS.
profile_makios() {
	profile_standard
	profile_abbrev="makios"
	title="MakiOS"
	desc="MakiOS live: escritorio centrado en la virtualización (KVM/QEMU + libvirt)"
	arch="x86_64"
	kernel_flavors="lts"
	kernel_cmdline="quiet"
	boot_addons="amd-ucode intel-ucode"
	initfs_cmdline="modules=loop,squashfs,sd-mod,usb-storage quiet"
	hostname="makios"
	apkovl="genapkovl-makios.sh"
	apks="$apks
		makios
		eudev udev-init-scripts udev-init-scripts-openrc
		seatd-openrc dbus-openrc libvirt-daemon-openrc
		linux-firmware-amdgpu linux-firmware-i915 linux-firmware-nvidia linux-firmware-radeon
		mesa-dri-gallium mesa-egl mesa-gbm
		font-dejavu
		dhcpcd dhcpcd-openrc
		linux-lts linux-firmware-none mkinitfs
		sfdisk e2fsprogs dosfstools mtools grub grub-bios grub-efi efibootmgr syslinux
		"
}
