SUMMARY = "Wireless Android Auto for the dongle"
DESCRIPTION = "Relays Android Auto between the phone (WiFi) and the car (USB). Runs instead of CatPlay, never next to it."
LICENSE = "GPL-2.0-only"
LIC_FILES_CHKSUM = "file://${COMMON_LICENSE_DIR}/GPL-2.0-only;md5=801f80980d171dd6425610833a22dbe6"

FILESEXTRAPATHS:prepend := "${THISDIR}/files:"
SRC_URI = "file://android-auto"
S = "${UNPACKDIR}/android-auto"

RDEPENDS:${PN} = "usb-f-fs"

# "" = installed but never started, "on" = enabled, "on hide" = enabled, and the
# car sees nothing on USB until a phone is there.
CATPLAY_ANDROID_AUTO ?= ""

DEBUG_BUILD = "0"
inherit c2a-rust-app

do_install:append() {
    install -d ${D}${sysconfdir}/android-auto
    for f in ${CATPLAY_ANDROID_AUTO}; do touch ${D}${sysconfdir}/android-auto/$f; done
}

FILES:${PN} += "${sysconfdir}/android-auto"
