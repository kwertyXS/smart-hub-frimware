################################################################################
#
# smarthub-runtime
#
################################################################################

SMARTHUB_RUNTIME_VERSION = 0.1.0
SMARTHUB_RUNTIME_SITE = $(BR2_EXTERNAL_SMARTHUB_PATH)/../apps/smarthub-runtime
SMARTHUB_RUNTIME_SITE_METHOD = local
SMARTHUB_RUNTIME_OVERRIDE_SRCDIR_RSYNC_EXCLUSIONS = --exclude target/
SMARTHUB_RUNTIME_LICENSE = MIT
SMARTHUB_RUNTIME_LICENSE_FILES = LICENSE
SMARTHUB_RUNTIME_DEPENDENCIES = mosquitto ca-certificates
SMARTHUB_RUNTIME_CARGO_ENV = CARGO_BUILD_JOBS=$(if $(SMARTHUB_BUILD_JOBS),$(SMARTHUB_BUILD_JOBS),8)
SMARTHUB_RUNTIME_VENDOR_HASH = $(shell sha256sum "$(SMARTHUB_RUNTIME_SITE)/Cargo.lock" | cut -d ' ' -f1)
SMARTHUB_RUNTIME_VENDOR_DIR = $(DL_DIR)/smarthub-runtime-vendor/$(SMARTHUB_RUNTIME_VENDOR_HASH)

define SMARTHUB_RUNTIME_CONFIGURE_VENDOR
	test -f $(SMARTHUB_RUNTIME_VENDOR_DIR)/.smarthub-lock.sha256 || \
		{ echo 'Run make runtime-deps before building the runtime package'; exit 1; }
	mkdir -p $(@D)/.cargo
	printf '%s\n' '[source.crates-io]' 'replace-with = "smarthub-vendor"' \
		'[source.smarthub-vendor]' 'directory = "$(SMARTHUB_RUNTIME_VENDOR_DIR)"' > $(@D)/.cargo/config.toml
endef
SMARTHUB_RUNTIME_POST_RSYNC_HOOKS += SMARTHUB_RUNTIME_CONFIGURE_VENDOR

define SMARTHUB_RUNTIME_INSTALL_CONFIG
	$(INSTALL) -D -m 0644 $(SMARTHUB_RUNTIME_PKGDIR)/config.json $(TARGET_DIR)/etc/smarthub/config.json
	$(INSTALL) -D -m 0755 $(SMARTHUB_RUNTIME_PKGDIR)/smarthub-bench $(TARGET_DIR)/usr/bin/smarthub-bench
	$(INSTALL) -D -m 0644 $(SMARTHUB_RUNTIME_PKGDIR)/mosquitto.conf $(TARGET_DIR)/etc/mosquitto/mosquitto.conf
endef
SMARTHUB_RUNTIME_POST_INSTALL_TARGET_HOOKS += SMARTHUB_RUNTIME_INSTALL_CONFIG

define SMARTHUB_RUNTIME_INSTALL_INIT_SYSV
	$(INSTALL) -D -m 0755 $(SMARTHUB_RUNTIME_PKGDIR)/S60smarthub $(TARGET_DIR)/etc/init.d/S60smarthub
endef

$(eval $(cargo-package))
