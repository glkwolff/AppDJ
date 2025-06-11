// ==============================================================================
// #include "AppState.h"
// #include "../Engine/Track.h"
AppState::AppState() {}

void AppState::addTrack(std::unique_ptr<Track> newTrack) {
    tracks.add(newTrack.release());
    sendChangeMessage(); // Notifica os 'ouvintes' (a UI) que o estado mudou
}

Track* AppState::getTrack(int index) {
    return tracks[index];
}

int AppState::getNumTracks() const {
    return tracks.size();
}

// ==============================================================================