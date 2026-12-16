// SPDX-License-Identifier: AGPL-3.0-or-later
//
// omaflake-sound-default [--input] (plan B209): makes "omaflake Sound" the guest's default output (and the system's,
// for alerts); with --input also the default input – the VM has the Mac's microphone. omaflake runs it over SSH after
// each start of a VM with sound – then the runner listens for the plug-in. Waits up to 20 s for the device (coreaudiod
// loads plug-ins after the login). Exit 0: set; 1: no such device or not set.

#include <CoreAudio/CoreAudio.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

static AudioObjectID device(CFStringRef uid) {
    AudioObjectPropertyAddress a = {kAudioHardwarePropertyTranslateUIDToDevice, kAudioObjectPropertyScopeGlobal,
                                    kAudioObjectPropertyElementMain};
    AudioObjectID id = kAudioObjectUnknown;
    UInt32 size = sizeof id;
    AudioObjectGetPropertyData(kAudioObjectSystemObject, &a, sizeof uid, &uid, &size, &id);
    return id;
}

static OSStatus set(AudioObjectPropertySelector selector, AudioObjectID id) {
    AudioObjectPropertyAddress a = {selector, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain};
    return AudioObjectSetPropertyData(kAudioObjectSystemObject, &a, 0, NULL, sizeof id, &id);
}

int main(int argc, char **argv) {
    int input = argc > 1 && strcmp(argv[1], "--input") == 0;
    CFStringRef uid = CFSTR("org.omaflake.sound.device");
    AudioObjectID id = kAudioObjectUnknown;
    for (int i = 0; i < 40 && (id = device(uid)) == kAudioObjectUnknown; i++) usleep(500000);
    if (id == kAudioObjectUnknown) { fprintf(stderr, "omaflake Sound: no such device\n"); return 1; }
    OSStatus a = set(kAudioHardwarePropertyDefaultOutputDevice, id);
    OSStatus b = set(kAudioHardwarePropertyDefaultSystemOutputDevice, id);
    OSStatus c = input ? set(kAudioHardwarePropertyDefaultInputDevice, id) : 0;
    if (a || b || c) {
        fprintf(stderr, "omaflake Sound: could not set the default devices (%d, %d, %d)\n", (int)a, (int)b, (int)c);
        return 1;
    }
    return 0;
}
