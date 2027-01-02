SUMMARY = "CatPlay debug bring-up init (USB-ACM root shell + hardware diagnostics)"
LICENSE = "MIT"
LIC_FILES_CHKSUM = "file://${COREBASE}/meta/files/common-licenses/MIT;md5=0835ade698e0bcf8506ecda2f7b4f302"

SRC_URI = "file://c2a-debug-init"
S = "${UNPACKDIR}"

RDEPENDS:${PN} = "busybox"

do_install() {
    install -d ${D}${bindir}
    install -m 0755 ${UNPACKDIR}/c2a-debug-init ${D}${bindir}/c2a-debug-init
}

FILES:${PN} = "${bindir}/c2a-debug-init"
