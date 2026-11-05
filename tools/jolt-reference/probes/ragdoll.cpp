// Falling human ragdoll (the samples' procedural rig) on a box floor; prints body poses.
// Arguments: [lift=0.5] [fixed|point|cone]; any argument prints only the lowest point and the active state.
#include <Jolt/Jolt.h>
#include <Jolt/RegisterTypes.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Physics/PhysicsSettings.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/CapsuleShape.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Constraints/SwingTwistConstraint.h>
#include <Jolt/Physics/Ragdoll/Ragdoll.h>
#include <Jolt/Physics/Constraints/FixedConstraint.h>
#include <Jolt/Physics/Constraints/PointConstraint.h>
#include <Jolt/Physics/Constraints/ConeConstraint.h>
#include <cstdlib>
#include <cstring>
#include <cstdio>
using namespace JPH;
namespace Layers { static constexpr ObjectLayer NON_MOVING = 0, MOVING = 1; }
class OLP : public ObjectLayerPairFilter { public: bool ShouldCollide(ObjectLayer a, ObjectLayer b) const override { return a == Layers::MOVING || b == Layers::MOVING; } };
class BPL : public BroadPhaseLayerInterface { public: uint GetNumBroadPhaseLayers() const override { return 2; } BroadPhaseLayer GetBroadPhaseLayer(ObjectLayer l) const override { return BroadPhaseLayer((uint8)l); }
#if defined(JPH_EXTERNAL_PROFILE) || defined(JPH_PROFILE_ENABLED)
const char *GetBroadPhaseLayerName(BroadPhaseLayer) const override { return ""; }
#endif
};
class OVB : public ObjectVsBroadPhaseLayerFilter { public: bool ShouldCollide(ObjectLayer a, BroadPhaseLayer b) const override { return a == Layers::MOVING || b.GetValue() == 1; } };

// Copied from the samples' RagdollLoader::sCreate.
static bool sFixed = false, sPoint = false, sCone = false;
static RagdollSettings *sCreate()
{
	Ref<Skeleton> skeleton = new Skeleton;
	uint lower_body = skeleton->AddJoint("LowerBody");
	uint mid_body = skeleton->AddJoint("MidBody", lower_body);
	uint upper_body = skeleton->AddJoint("UpperBody", mid_body);
	skeleton->AddJoint("Head", upper_body);
	uint upper_arm_l = skeleton->AddJoint("UpperArmL", upper_body);
	uint upper_arm_r = skeleton->AddJoint("UpperArmR", upper_body);
	skeleton->AddJoint("LowerArmL", upper_arm_l);
	skeleton->AddJoint("LowerArmR", upper_arm_r);
	uint upper_leg_l = skeleton->AddJoint("UpperLegL", lower_body);
	uint upper_leg_r = skeleton->AddJoint("UpperLegR", lower_body);
	skeleton->AddJoint("LowerLegL", upper_leg_l);
	skeleton->AddJoint("LowerLegR", upper_leg_r);
	Ref<Shape> shapes[] = {
		new CapsuleShape(0.15f, 0.10f), new CapsuleShape(0.15f, 0.10f), new CapsuleShape(0.15f, 0.10f), new CapsuleShape(0.075f, 0.10f),
		new CapsuleShape(0.15f, 0.06f), new CapsuleShape(0.15f, 0.06f), new CapsuleShape(0.15f, 0.05f), new CapsuleShape(0.15f, 0.05f),
		new CapsuleShape(0.2f, 0.075f), new CapsuleShape(0.2f, 0.075f), new CapsuleShape(0.2f, 0.06f), new CapsuleShape(0.2f, 0.06f),
	};
	RVec3 positions[] = {
		RVec3(0, 1.15f, 0), RVec3(0, 1.35f, 0), RVec3(0, 1.55f, 0), RVec3(0, 1.825f, 0),
		RVec3(-0.425f, 1.55f, 0), RVec3(0.425f, 1.55f, 0), RVec3(-0.8f, 1.55f, 0), RVec3(0.8f, 1.55f, 0),
		RVec3(-0.15f, 0.8f, 0), RVec3(0.15f, 0.8f, 0), RVec3(-0.15f, 0.3f, 0), RVec3(0.15f, 0.3f, 0),
	};
	Quat r = Quat::sRotation(Vec3::sAxisZ(), 0.5f * JPH_PI), i = Quat::sIdentity();
	Quat rotations[] = { r, r, r, i, r, r, r, r, i, i, i, i };
	RVec3 constraint_positions[] = {
		RVec3::sZero(), RVec3(0, 1.25f, 0), RVec3(0, 1.45f, 0), RVec3(0, 1.65f, 0),
		RVec3(-0.225f, 1.55f, 0), RVec3(0.225f, 1.55f, 0), RVec3(-0.65f, 1.55f, 0), RVec3(0.65f, 1.55f, 0),
		RVec3(-0.15f, 1.05f, 0), RVec3(0.15f, 1.05f, 0), RVec3(-0.15f, 0.55f, 0), RVec3(0.15f, 0.55f, 0),
	};
	Vec3 twist_axis[] = {
		Vec3::sZero(), Vec3::sAxisY(), Vec3::sAxisY(), Vec3::sAxisY(), -Vec3::sAxisX(), Vec3::sAxisX(),
		-Vec3::sAxisX(), Vec3::sAxisX(), -Vec3::sAxisY(), -Vec3::sAxisY(), -Vec3::sAxisY(), -Vec3::sAxisY(),
	};
	float twist_angle[] = { 0, 5, 5, 90, 45, 45, 45, 45, 45, 45, 45, 45 };
	float normal_angle[] = { 0, 10, 10, 45, 90, 90, 0, 0, 45, 45, 0, 0 };
	float plane_angle[] = { 0, 10, 10, 45, 45, 45, 90, 90, 45, 45, 60, 60 };
	RagdollSettings *settings = new RagdollSettings;
	settings->mSkeleton = skeleton;
	settings->mParts.resize(skeleton->GetJointCount());
	for (int p = 0; p < skeleton->GetJointCount(); ++p)
	{
		RagdollSettings::Part &part = settings->mParts[p];
		part.SetShape(shapes[p]);
		part.mPosition = positions[p];
		part.mRotation = rotations[p];
		part.mMotionType = EMotionType::Dynamic;
		part.mObjectLayer = Layers::MOVING;
		if (p > 0)
		{
			SwingTwistConstraintSettings *constraint = new SwingTwistConstraintSettings;
			constraint->mDrawConstraintSize = 0.1f;
			constraint->mPosition1 = constraint->mPosition2 = constraint_positions[p];
			constraint->mTwistAxis1 = constraint->mTwistAxis2 = twist_axis[p];
			constraint->mPlaneAxis1 = constraint->mPlaneAxis2 = Vec3::sAxisZ();
			constraint->mTwistMinAngle = -DegreesToRadians(twist_angle[p]);
			constraint->mTwistMaxAngle = DegreesToRadians(twist_angle[p]);
			constraint->mNormalHalfConeAngle = DegreesToRadians(normal_angle[p]);
			constraint->mPlaneHalfConeAngle = DegreesToRadians(plane_angle[p]);
			part.mToParent = constraint;
			if (sPoint) { PointConstraintSettings *f = new PointConstraintSettings(); f->mPoint1 = f->mPoint2 = constraint_positions[p]; part.mToParent = f; }
			if (sCone) { ConeConstraintSettings *f = new ConeConstraintSettings(); f->mPoint1 = f->mPoint2 = constraint_positions[p]; f->mTwistAxis1 = f->mTwistAxis2 = twist_axis[p]; f->mHalfConeAngle = DegreesToRadians(normal_angle[p]); part.mToParent = f; }
			if (sFixed) { FixedConstraintSettings *f = new FixedConstraintSettings(); f->mPoint1 = f->mPoint2 = constraint_positions[p]; part.mToParent = f; }
		}
	}
	settings->Stabilize();
	settings->CalculateConstraintPriorities();
	settings->DisableParentChildCollisions();
	settings->CalculateBodyIndexToConstraintIndex();
	return settings;
}

int main(int argc, char **argv)
{
	float lift = argc > 1 ? (float)atof(argv[1]) : 0.5f; sFixed = argc > 2 && strcmp(argv[2], "fixed") == 0; sPoint = argc > 2 && strcmp(argv[2], "point") == 0; sCone = argc > 2 && strcmp(argv[2], "cone") == 0; bool quiet = argc > 1;
	RegisterDefaultAllocator(); Factory::sInstance = new Factory(); RegisterTypes();
	TempAllocatorImpl temp(64 << 20); JobSystemSingleThreaded js(cMaxPhysicsJobs);
	BPL bpl; OVB ovb; OLP olp;
	PhysicsSystem ps;
	ps.Init(1024, 0, 4096, 4096, bpl, ovb, olp);
	ps.GetBodyInterface().CreateAndAddBody(BodyCreationSettings(new BoxShape(Vec3(100, 1, 100), 0.0f), RVec3(0, -1, 0), Quat::sIdentity(), EMotionType::Static, Layers::NON_MOVING), EActivation::DontActivate);

	Ref<RagdollSettings> settings = sCreate();
	// Print stabilized masses
	for (auto &p : settings->mParts)
		printf("mass %.7f inertia %.7f %.7f %.7f\n", p.mMassPropertiesOverride.mMass, p.mMassPropertiesOverride.mInertia(0, 0), p.mMassPropertiesOverride.mInertia(1, 1), p.mMassPropertiesOverride.mInertia(2, 2));
	for (auto &p : settings->mParts)
		printf("priority %u\n", p.mToParent ? p.mToParent->mConstraintPriority : 0u);
	Ref<Ragdoll> ragdoll = settings->CreateRagdoll(1, 0, &ps);
	ragdoll->AddToPhysicsSystem(EActivation::Activate);

	// Lift by 0.5 m and tip forward by 0.3 rad around the root.
	SkeletonPose pose;
	pose.SetSkeleton(settings->GetSkeleton());
	ragdoll->GetPose(pose);
	pose.SetRootOffset(pose.GetRootOffset() + RVec3(0, lift, 0));
	Mat44 tip = Mat44::sRotation(Vec3::sAxisX(), 0.3f);
	for (Mat44 &m : pose.GetJointMatrices())
		m = tip * m;
	ragdoll->SetPose(pose);

	float lowest = 1e9f;
	for (int step = 1; step <= (quiet ? 600 : 180); ++step)
	{
		ps.Update(1.0f / 60.0f, 1, &temp, &js);
		float l = ragdoll->GetWorldSpaceBounds().mMin.GetY();
		if (l < lowest) { lowest = l; }
		if (quiet && step % 60 == 0 && (sPoint || sCone)) printf("t %d active %d\n", step / 60, ragdoll->IsActive() ? 1 : 0);
		if (quiet) { if (step == 600) printf("lowest during %f at rest %f active %d\n", lowest, l, ragdoll->IsActive() ? 1 : 0); continue; }
		if (step % 30 == 0)
		{
			printf("step %d active %d\n", step, ragdoll->IsActive() ? 1 : 0);
			for (int b = 0; b < (int)ragdoll->GetBodyCount(); ++b)
			{
				RVec3 p; Quat q;
				ps.GetBodyInterface().GetPositionAndRotation(ragdoll->GetBodyID(b), p, q);
				printf("  %d %.6f %.6f %.6f  %.6f %.6f %.6f %.6f\n", b, (double)p.GetX(), (double)p.GetY(), (double)p.GetZ(), q.GetX(), q.GetY(), q.GetZ(), q.GetW());
			}
		}
	}
	return 0;
}
