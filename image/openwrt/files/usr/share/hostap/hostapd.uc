// In place of OpenWrt's own, which takes hostapd's networks from netifd and removes every radio's
// interface as hostapd ends: the HAL hands hostapd its configuration files. hostapd crashes without a
// script that gives it an object.
return {};
