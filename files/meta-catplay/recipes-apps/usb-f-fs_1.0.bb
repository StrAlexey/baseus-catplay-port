SUMMARY = "FunctionFS as a module, built from the kernel's own source"
DESCRIPTION = "Android Auto needs FunctionFS. As a separate module it leaves the kernel image unchanged."
LICENSE = "GPL-2.0-only"
LIC_FILES_CHKSUM = "file://${COMMON_LICENSE_DIR}/GPL-2.0-only;md5=801f80980d171dd6425610833a22dbe6"

inherit module

FILESEXTRAPATHS:prepend := "${THISDIR}/files/usb-f-fs:"
SRC_URI = "file://Makefile"
S = "${UNPACKDIR}"

EXTRA_OEMAKE += "-C ${STAGING_KERNEL_DIR} M=${S} KCFLAGS=-O2"

do_configure:prepend() {
    install -m 0644 ${STAGING_KERNEL_DIR}/drivers/usb/gadget/function/f_fs.c ${S}/
}
