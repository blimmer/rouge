
    private static final int UPDATE_PENDING = -1;
    private static final int UPDATE_FAILED = -2;
    private static final int IMMEDIATE = com.google.android.play.core.install.model.AppUpdateType.IMMEDIATE;
    private volatile int rougeUpdateState;
    private volatile int rougeFlowResult;
    private boolean rougeChecksEnabled;
    private boolean rougeFlowActive;

    private com.google.android.play.core.appupdate.AppUpdateManager updateManager() {
        return com.google.android.play.core.appupdate.AppUpdateManagerFactory.create(this);
    }

    private boolean inProgress(com.google.android.play.core.appupdate.AppUpdateInfo info) {
        return info.updateAvailability() == com.google.android.play.core.install.model.UpdateAvailability.DEVELOPER_TRIGGERED_UPDATE_IN_PROGRESS;
    }

    private boolean offered(com.google.android.play.core.appupdate.AppUpdateInfo info) {
        return inProgress(info)
            || (info.updateAvailability() == com.google.android.play.core.install.model.UpdateAvailability.UPDATE_AVAILABLE
                && info.isUpdateTypeAllowed(IMMEDIATE));
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (rougeChecksEnabled && !rougeFlowActive) {
            updateManager().getAppUpdateInfo().addOnSuccessListener(info -> {
                if (inProgress(info)) launchUpdate(info);
            });
        }
    }

    public int rougeCheckForUpdate() {
        rougeUpdateState = UPDATE_PENDING;
        runOnUiThread(() -> {
            rougeChecksEnabled = true;
            updateManager().getAppUpdateInfo().addOnSuccessListener(info -> {
                rougeUpdateState = offered(info) ? info.availableVersionCode() : 0;
                if (inProgress(info)) launchUpdate(info);
            }).addOnFailureListener(error -> rougeUpdateState = UPDATE_FAILED);
        });
        return 0;
    }

    public int rougeUpdateState() {
        return rougeUpdateState;
    }

    public int rougeStartUpdate() {
        rougeFlowResult = UPDATE_PENDING;
        runOnUiThread(() -> {
            if (rougeFlowActive) return;
            updateManager().getAppUpdateInfo().addOnSuccessListener(info -> {
                if (offered(info)) launchUpdate(info);
                else rougeFlowResult = UPDATE_FAILED;
            }).addOnFailureListener(error -> rougeFlowResult = UPDATE_FAILED);
        });
        return 1;
    }

    public int rougeUpdateResult() {
        return rougeFlowResult;
    }

    private void launchUpdate(com.google.android.play.core.appupdate.AppUpdateInfo info) {
        if (rougeFlowActive) return;
        rougeFlowActive = true;
        rougeFlowResult = UPDATE_PENDING;
        updateManager().startUpdateFlow(info, this, com.google.android.play.core.appupdate.AppUpdateOptions.defaultOptions(IMMEDIATE))
            .addOnCompleteListener(task -> {
                rougeFlowActive = false;
                rougeFlowResult = task.isSuccessful() && (task.getResult() == RESULT_OK || task.getResult() == RESULT_CANCELED) ? 0 : UPDATE_FAILED;
            });
    }
