# Google Pixel 6 Pro: the maker's own hardware services OSmund can run. See docs/ANDROID-DRIVERS.md.
# Names and numbers only. The programs come from the owner's own factory image.
phone google,gs101-raven
set ro.hardware raven
set ro.vendor.build.type user
# Android's boot script says this when it is done; the power service waits for it
set vendor.powerhal.init 1

service power
  run /vendor/bin/hw/android.hardware.power-service.pixel-libperfmgr
  user 0
  offers android.hardware.power.IPower/default
  device /dev/cpu_dma_latency
