################################################################################
#
# smarthub-demo
#
################################################################################

SMARTHUB_DEMO_VERSION = 0.1.0
SMARTHUB_DEMO_SITE = $(BR2_EXTERNAL_SMARTHUB_PATH)/../apps/smarthub-demo
SMARTHUB_DEMO_SITE_METHOD = local
SMARTHUB_DEMO_OVERRIDE_SRCDIR_RSYNC_EXCLUSIONS = --exclude target/
SMARTHUB_DEMO_LICENSE = MIT
SMARTHUB_DEMO_LICENSE_FILES = LICENSE

$(eval $(cargo-package))
